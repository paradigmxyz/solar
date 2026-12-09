# Proof boundaries

An operation having semantics does not mean every occurrence of that operation
can be verified. A positive result covers the admitted inputs, observations and
assumptions in its audit record. It does not prove the Rust compiler, complete
pass or complete contract correct.

## Import correspondence

[Correspondence.lean](SolarTV/Correspondence.lean) proves that successful CFG
expansion preserves execution for every initial state. Instruction effects may
change state or terminate execution; missing nodes and exhausted expansion fuel
are unsupported, not successful outcomes. The theorem is generic in the state
and observation types. Its application determines which effects it covers.

For acyclic EVM regions, the Rust helper reparses the compiler-validated source
and exports reachable instruction identities and control edges. It does not
consume the Python importer's execution tree. A generated Lean certificate
checks that graph's expansion against the separate tree and applies
`expansion_correct` and `EVM.Region.toTree_correct`. Changing both sides of a
pair to the same incorrect tree therefore cannot turn a corrupt import into a
proof. The projected stack, memory, transfer stack growth and terminal effects
must agree with the source graph.
An entry theorem then links the actual function used by the pair proof to that
graph, with the requested entry label, incoming stack height and input types.
Checking an unused code declaration is insufficient; corruption tests also
replace the execution function while leaving its checked code tree intact.

Pure cyclic EVM regions have a narrower route: kernel-checked equality of the
independent source graphs implies equal executions for every bound and initial
state. This proves no termination assumption and never equates successful
execution with bounded exhaustion. It currently handles graph-preserving cleanup,
including removal of unreachable blocks; loop rewriting that needs a simulation
or invariant is unsupported. Memory/state operations in this route are rejected.

Pure acyclic scalar MIR imports are checked against the direct typed SSA
interpreter in Lean using the independent Rust schema export. Arguments and the
single result retain their integer widths from i1 through i256. Certificates
cover predecessor-sensitive phis, switches, branches, casts and checked
arithmetic, including exact failure payloads. The independent signature must
match the imported signature; retagging an i1 input as i256 is rejected.

The generated obligation quantifies every typed argument and links the actual
imported function to successful interpreter execution. Unsupported execution and
fuel exhaustion cannot satisfy it. Corruption regressions invert a branch,
change phi selection, omit an overflow check and exhaust the source interpreter.
Internal calls, memory effects, ABI entrypoints and symbolic checked powers
remain outside this certificate. Those modes retain their explicit importer
boundary; absent `import_correspondence` evidence never means a certificate.

The real `phi`, `switch`, `typed-branch`, `casts` and `checked` example pairs
now require both import certificates: ten imports previously outside the
straight-line i256 certificate. Their broken variants still require matching
Lean and native counterexamples. This expands certified import coverage; the
separate real-contract sampling denominator below is unchanged.

The compiler parser, Rust source normalizer/schema exporter, and opcode mapping
remain trusted. Backend placement has checked bindings for the fragments below.
Independent replay checks concrete witnesses against the original interpreters.
The permitted proof axioms remain `propext`,
`Classical.choice` and `Quot.sound`; generated positive proofs reject others.

### Checked typed MIR tables

`validator/source_mir.py` decodes the canonical capture directly. It resolves
types from source signatures, named aggregates, casts, result annotations and
operand constraints. Address-producing instructions retain their annotated
width when the compiler widens their result to a full word.
Function and block IDs come from declaration order. The exported local IDs
serve as an injective renaming witness. The decoder reads the operand order
from the capture, including the conversion from written MIR shift order to
the interpreter's EVM order. Phi inputs retain their predecessor labels and
can refer to values from later blocks. Named calls resolve through the source
function table.

The generated Lean modules require equality between this decoding and the
actual function table supplied to execution. Entry certificates also bind the
executed dispatch index. This replaces the constructor renderer's unchecked
translation for the admitted canonical dialect. The scope includes nested
products and slices, typed memory, storage, raw external calls, the scalar ABI
dispatchers, and the memory and storage loops. There is no execution or
unrolling bound in the import equality.

Negative tests change operand order, branches, calls, function IDs, integer
widths, and opcode identities. Lean rejects each changed table. Malformed
source and duplicate local IDs fail at the import boundary. The reports name
the equality and record the capture provenance, independent text decoder,
fork pricing catalog and Lean execution semantics that still supply the
inputs.

### Checked scheduled EVM graphs

The structural graph-identity path decodes both input files independently
of the Rust graph export. It checks the operation identities, entry,
reachable edges and fallthrough stack-growth conditions in Lean. A cycle
carrying storage or memory effects is admitted when the checked graphs
are equal. The theorem quantifies every initial state and execution bound
under the shared node handlers. A regression changes the same storage
read to a memory read in both exported graphs and fails at the source
binding.

The certificate checks graph data. The compiler text format, independent
decoder and shared node handlers remain within its stated boundary.

### Checked finalized artifact bindings

The independent typed MIR and reachable EVM IR graph checks cover the compiled
`AmsterdamStateful` module. Lean also assembles its finalized EVM IR and the
four-selector `AdapterRoutes` runtime. Assembly derives concrete label offsets
and PUSH widths, then compares the complete runtime image. The ABI check reads
selector cases from both the MIR switch and the bytecode and checks that each
physical case points to a decoded `JUMPDEST`. The joint adapter theorem connects
the actual taken routes to the translated MIR stage. The capture assumptions,
negative controls, Rust observations, and pinned Lean receipts are recorded in
the [backend handoff](BACKEND_HANDOFF.md#exact-captures-and-physical-layout).

### Checked emitted relocations

`check_relocations.py` checks the compiler's library and immutable
reference ranges against the actual PUSH encodings. Lean checks the
prefix decoder through each opcode, the operand width and the immediate
value. A patch assembled from the unresolved artifact can change only
the recorded payload bytes. Moving a reference inside another PUSH or
changing an opcode outside the patch fails the check.

The compiler-scheduled linked runtime moves the library operand from
offset 37 to 57. The creation offset moves from 54 to 74. Lean checks
the emitted linked image at its own offsets. Pinned Rust executes both
creation images and both resulting library callers. The immutable
reference at offset 25 is bound to the 32-byte constructor value in the
runtime that Rust returns. The getter independently returns that value.
Capture preserves ABI, creation and runtime output in both compiler
configurations. The report names compiler reference attribution and
the Rust deployment witness as retained inputs.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_relocations.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-relocations-proof
```

Deletion-only MIR function tables have a separate structural certificate in
`MIR/Transforms/FunctionDCE.lean`. Each surviving declaration is identical,
including its interface, attributes and instructions. The kernel checks that
every surviving named reference is closed over the retained table and every
external root remains. An induction proves equality of execution for every step
bound, with arbitrary primitive steps, state, saved caller continuations and
observations. Calls, tail calls, returns, cycles and recursion are included;
there is no termination assumption or fixed unrolling depth.

This is a named-call-machine theorem, not an instruction interpreter import
certificate. The compiler parser/display, extraction of named references and
binding to that call machine are trusted. The theorem permits entry only into
the retained closed set: a removed function is never validated as an entry.
Numeric function-pointer dispatchers and backend-memory records are rejected.
Physical gas, code placement and numeric function identities remain outside the
claim. Reports distinguish this module-level structural certificate from local
instruction proofs and retain `whole_pass: false`. Changed surviving bodies,
global declarations or phases, deleted external roots and missing call targets
are unsupported. A changed live result has an independent semantic
counterexample in `examples/mir/function-dce/`.

Deletion-only SSA changes inside cyclic MIR have a contextual simulation in
`MIR/Transforms/DeadSSA.lean`. Independent typed source exports retain every
block, phi group, transfer and ordered effect. A local-ID correspondence must be
injective and preserve every retained operand and definition. The kernel checks
the generated action programs against exact erasure of the original program,
then checks that no retained read refers to an erased definition, including phi
backedges and terminal observations. Only total scalar operations and typed
slice construction or projection can be classified as silent. The
`MIR/Transforms/DeadSlice.lean` lemmas use the direct interpreter to show these
slice operations only update a local. Construction takes defined pointer and
length words, and projection checks the field index and type with its address
space. The checker retains loads, storage reads, checked arithmetic and
allocations. The live-projection regression also checks that a changed storage
write yields the same counterexample in Lean and Rust.

The theorem preserves live registers and arbitrary shared state after every
block. It quantifies all effect and transfer handlers, initial values and
block-transfer bounds. Failures propagate immediately; cycles require neither
fixed unrolling nor a termination hypothesis. Equality at one exhausted budget
does not establish verification. All-budget equality follows from the kernel's
block simulation. Logical fuel counts blocks, so this is a stuttering theorem,
not equality of instruction work or physical gas consumption.

Source/schema export, injective local-ID normalization, total-pure classification
and binding to the action machine remain trusted. This is not direct typed SSA
interpreter correspondence. Opaque supplied callees must be unchanged and may
not re-enter the changed function. Code/GAS observers, external messages,
placement queries, backend records and undefined operands are excluded. SSTORE
remains a potentially failing effect; scalar pricing and its effect on the
EIP-2200 sentry are not certified. A corrupt generated program, changed phi
backedge, live operand, effect or supplied callee is rejected. The broken-store
and checked-underflow regressions have independent runtime counterexamples.

The calldata scan certificate takes the next step beyond deletion-only loops.
It matches the complete exported `stopAt` CFGs against typed templates in
`MIR/Transforms/CalldataInduction.lean`, including the unchanged ABI and revert
blocks, both phi predecessors, the early exit and the scratch-memory return.
Its logical loop projection relates the cursor to `base + (index << 5)` in
256-bit arithmetic. A successful ABI length guard implies a length below
`2^251`, so word offsets stay injective even if the cursor wraps around the
base. Induction preserves the guard, calldata read and recovered index on every
visit. A separate termination theorem bounds visits by the input length plus
one. The typed CFG projection and the parser/schema export remain trusted.
The real pass capture has direct Lean and Rust execution checks for empty,
matching, exhausted and malformed inputs. A doubled stride produces matching
counterexamples from both interpreters.

The stateful `ContinuedCounter.fill` certificate executes both captured
functions via `MIR.State.runStores`. Its kernel theorem projects the traced
execution to the ordinary MIR interpreter. Each run completes within 128
work units and produces the same eight ordered MSTOREs, final memory,
journal and ABI return. This covers arbitrary aligned memory up to 64 KiB,
including expansion, and any aligned heap floor at least 128 with 224
bytes of room in that model. The kernel derives the first pointer loop's
exit displacement of 64 bytes and its recovered index of 2, then executes
the receiving phi and both later loops. The changed handoff recovers 1 and
overwrites the second array element. Independent Rust replay checks that
counterexample. The compiler parser, schema export and constructor renderer
remain trusted. The theorem prices no MIR instructions.

The runtime-bounded `WrappingBounds.fillWords` certificate binds both full
typed CFGs, including checked allocation, the fast and slow loops, and
ABI publication. Its proof derives the pointer sentinel bound from the
allocation and fast-edge guards. The affine invariant preserves the two
loop forms for arbitrary shared effects, including live header reads,
ordered stores and the first failure. A rank proves that a valid logical
execution finishes within the runtime bound of `min(length, count) + 1`
header visits. The compiler parser, typed SSA export and CFG projection
remain trusted. Direct Lean and Rust replay checks a corrupted stride
against the real IR.

`MIR/Transforms/LoopSimulation.lean` also supports user-proved cutpoint
invariants over two typed MIR machines. Positive segments connect each
logical step to primitive transitions. This permits different numbers of
primitive steps while preserving ordered effect prefixes, terminal
observations and divergence. The typed example
`examples/mir/loop-simulation/Proof.lean` verifies a memory-writing loop
with a jump on one backedge. New CFG shapes need a checked invariant and
either a direct segment proof or a reported projection boundary.

Complete unused named-type table erasure has a separate resolved-data theorem
in `MIR/Transforms/TypeDCE.lean`. Each source module is independently parsed and
validated. All functions are exported, including unreachable bodies, with
structural types resolved in parameters, results, operands and operations. The
kernel checks these complete typed graphs and the full retained canonical text
for equality. Functions, numeric identities, order, phase, linked declarations,
attributes and executable lines must remain unchanged. Partial table rewrites
and simultaneous function removal are rejected.

The theorem covers every initial state, work bound and interpreter of the
resolved data. It does not execute unsupported operations, invent GAS results,
assume that loops terminate or accept two matching model errors. The separate
module export is explicitly structural: ordinary source/replay requests keep
their GAS execution restrictions. Compiler parsing, schema export and typed
constructor rendering remain trusted; primitive instruction implementations,
physical gas and backend layout remain outside this structural certificate.
Reports identify `resolved-type-table-erasure`, retain module scope with
`whole_pass: false`, list every retained function and erased type, and hash the
independent resolved graphs. Tests reject corrupted resolved data despite equal
retained text. The real pass pair and a wrong-store kernel/native witness are
in `examples/mir/type-pruning/`.

Allocation coalescing has a separate conditional prefix certificate in
`MIR/Transforms/CoalesceAlloc.lean`. Kernel-checked normalization separates the
ordered data writes from reservation updates. It proves equality of complete
byte-memory functions, active sizes and final cursors for arbitrary initial
contents, then applies an arbitrary identical continuation. Reachable callee
bodies and all ordered call arguments must match; recursion back into the
changed constructor is rejected. Unchanged loops are not unrolled, summarized
as successful calls or treated as matching model errors.

The claim covers only the selected constructor. Changed bodies outside its
transitive call closure are recorded and excluded, not certified. Shared
declarations, function interfaces and numeric table order must agree, and
function-pointer dispatchers remain unsupported. Named-reference extraction
and its binding to the call graph remain trusted.

The producer contract explicitly requires an aligned FMP of at least 128,
matching the word at `0x40`, a nonwrapping total reservation below `2^64`, and
aligned active memory including the FMP slot. This contract is not inferred
from arbitrary caller state. Establishing it at every call site remains an
obligation. The kernel checks source reservation extents and ordered writes;
the compiler parser/schema export, SSA projection, cached-cursor correspondence
and continuation binding remain trusted. Functional byte writes agree with the
shared byte-list operation within active memory. FMP overwrite and disjointness
laws are also kernel-proved. This remains an unpriced prefix certificate, not
direct SSA interpreter correspondence or a physical gas/layout theorem. An
aliasing FMP at 64 is a kernel counterexample when its safety contract is
removed. The reduced real pass and a wrong initializer with independent replay
are in `examples/mir/coalesce-allocs/`.

`MIR/Transforms/LowerAllocPrefix.lean` also proves that a first reservation's
lowered FMP load, constant word addition and FMP store implement the same
byte-memory update under this producer contract. The active size includes slot
`0x40`, and the cursor bound makes word addition agree with natural addition.
The projector recognizes only the uninterrupted initial sequence, including its
pointer cast and exact SSA operands. Later reservations on the lowered side and
all intermediate observations are rejected. The generated pair theorem applies
this bridge before the allocation-prefix theorem; it does not assume the
lowered operations are an abstract allocation without that kernel step. A
wrapping cursor is a kernel counterexample outside the contract. The reduced
real `lower-alloc` pair, wrong FMP-store counterexample with independent replay,
and malformed-sequence tests are in `examples/mir/allocation-lowering/` and
`tests/test_allocation_lowering.py`.

Fresh heap-floor reservations have a different, direct-state certificate in
`MIR/Transforms/FreshHeap.lean`. The named placement binding and its equality to
the current FMP are explicit producer obligations, not facts inferred for
arbitrary caller memory. Initial memory is aligned and includes bytes
`0x40..0x5f`; the aligned floor is at least 128 and the source reservation fits
the direct interpreter's 64 KiB work domain. These conditions imply a defined,
nonwrapping infallible reservation. Its complete byte-memory update is
kernel-proved. An explicit entry FMP write establishes the cursor condition,
and a non-vacuity theorem constructs valid states for every admitted extent.
The checker rejects an extent too large to admit any such state.

The generated pair theorem executes both complete independently exported typed
SSA bodies with arbitrary journal, byte contents, returndata and context under
that condition. It requires `MIR.State.equivalent`, so either model error or
exhaustion prevents a proof. There is no suffix projection, implicit placement
or successful-continuation assumption. The target opcode availability and
internal-entry mode match the direct importer; other context stays arbitrary.
Reports distinguish `producer-valid-fresh-heap-ssa` and retain the source
extent, constructor-renderer boundary and generated-proof fingerprint. Parser,
schema export and constructor rendering remain trusted. This conditional
function theorem does not establish that actual callers or backend placement
satisfy the producer obligation, or price physical gas. Real `lower-alloc`
output and a changed-store kernel/native witness are in
`examples/mir/fresh-heap/`; tests also demonstrate the invalidity of replacing
an arbitrary live FMP with an unrelated floor.

Unknown-height block windows also admit a narrower contextual prefix proof.
An independent Rust export includes every instruction and the terminal. Only a
fixed-price scalar/stack prefix may differ, and the complete remaining suffix
and physical successor must agree. A Lean theorem quantifies over every stack
and arbitrary live world, including all stack-limit cases. Equal-price prefixes
preserve all gas budgets; cheaper prefixes prove resource refinement and require
sufficient gas and a gas-insensitive continuation. Neither calls nor code-image
observers are admitted. The source exporter and opcode mapping remain trusted;
this route does not claim the CFG-expansion import certificate described above.
A failed universal proof is unsupported, since its hypothetical stack may be
unreachable. It never becomes an unreplayed wrong-code claim.

Unknown-height complete terminal regions now have a second route. The checked
CFG expansion and actual entry obligation quantify every incoming stack and
projected memory state, including underflow, overflow and a transfer's temporary
label push. No height, incoming constant or zero-initialized heap is assumed.
Caller addresses, call values, and calldata bytes are also arbitrary.
`CALLDATALOAD` uses the same zero-extending byte reader as direct frame
execution, `CALLER` widens the frame's 160-bit address, and `CALLVALUE` keeps
all 256 bits. Kernel-checked correspondence lemmas cover frame construction.
Size words are independently quantified, a conservative superset of
consistent frame contexts. A terminal region with a declared stack height
can use this certificate when its fixed-height projection cannot read the
frame context.
An iterative analysis of the independent source graph and reflected stack
effects guides finite underflow/overflow proof splits. These are tactic hints,
not assumptions: the theorem still quantifies every stack and live memory.
The importer still checks constant access ranges; dynamic targets, unknown
addresses, cycles and physical gas remain outside this route. Counterexamples
on hypothetical stacks are not claimed to be reachable compiler failures.

When an initial stack read exceeds the abstract constant-tracking list, the
importer obtains its input demand from the independently exported graph and
opcode schema. It retries tracking with that many unknown words, within the
32-word proof budget. Those words guide import analysis only. The generated
interpreter still receives the actual arbitrary stack, and the kernel checks
all shorter stacks, ordinary executions and stack-limit failures. A real CFG
coalescing regression starts with an incoming `DUP1`, stores its word twice and
returns both copies. Changing one read has matching Lean and native witnesses
from physical entry.

A serial three-second recheck of the full audit's 152 unsupported
`cfg-simplify-early` captures leaves all 152 unsupported. The reports are in
`target/tv-entry-demand-20261124/`. Input-demand tracking closes an importer
restriction, while the selected corpus still needs private-memory, stateful
continuation and resource correspondence. The recorded full-audit counts retain
their original semantics fingerprint.

The full serial regression suite at `19089442e1` passed 769 tests and 1,417
subtests in 6,548.97 seconds. Repository Python checks also passed, including
103 word-rule tests. The explicit two-worker concurrency test was deselected
to retain one proof job at a time. The compiler launcher forced `-j1`, and
both compiler and replay fingerprints remained unchanged. The environment,
command and log hash are retained in `target/tv-end-to-end-environment.json`.
This run used semantics
`5dad878e471c7f3c1215afdbf53d85bd9e28ab582a3c8c0ccb2da767fb7e4a1f`.

`EVMIR/MemoryProjection.lean` relates a chosen byte prefix and active-word
ledger to full byte memory. The prefix length is a parameter, including the
entire 64 KiB frame domain. Reads, big-endian word loads and Keccak agree for
explicitly bounded footprints, including zero-length reads at any offset.
Every successful full-memory expansion preserves the zero-extended reader.
For aligned memory within the 64 KiB model domain, projection commutes with
expansion and gives the same quadratic memory charge. This expansion theorem
also covers accesses beyond the prefix. Equal projected expansions from a
common original heap imply equality of the full expanded heaps, preserving
their unprojected bytes.

The fetched-instruction lemmas bind MLOAD, KECCAK256, RETURN and REVERT to the
frame interpreter's actual opcode byte. Opcode availability, price and arity
remain explicit configuration premises. The equations retain the interpreter's
gas, out-of-gas and model-error branches. A funded MLOAD theorem also equates
the reached stack and projected memory with the local instruction step, while
retaining the physical PC and remaining gas. The byte-order proof uses bitwise
lemmas. Root axiom guards check that these theorems depend only on `propext`
and `Quot.sound`.

`tests/test_memory_projection.py` instantiates the fetched MLOAD theorem on
compiler-emitted bytes at offsets 0, 1, 224, 1,024 and 65,504. Independent raw
`evm2` replay executes concrete prefixes with 1,056 or 65,536 bytes of active
memory, then checks the loaded word, MSIZE and exact remaining gas. Changing
the read address produces the independently computed different bytes and
expansion charges. Replacing MLOAD with POP loses its opcode proof and fails
in native execution. Word reads at offsets 225, 1,025 and 65,505 fail their
chosen footprint proofs.

`EVMIR/MemoryWrites.lean` binds MSTORE, MSTORE8 and MCOPY to fetched opcodes.
The frame model expands memory before writing, while the local model updates
its padded prefix and then the active size. The kernel proves that both orders
give the same projected result after successful frame expansion. MCOPY reads
the original source bytes before making any writes, including when the ranges
overlap. Source and destination may expand the heap in either order. The
separate expansion debits agree with the local charge for their combined
extent. A zero-length copy ignores both offsets and leaves memory unchanged.

The priced instruction equations retain out-of-gas and the exact remaining
gas. The raw instruction equations also retain errors from unsuccessful frame
expansions. Opcode rows, stack operands, alignment, footprint, and the 64 KiB
domain are explicit. Bounded writes preserve every zero-extended read outside
the prefix. Equal projected states and equal tails recover the full aligned
heaps in the model domain. The root axiom guards admit only `propext`,
`Classical.choice` and `Quot.sound` for these results.

The emitted-write regression checks MSTORE and MSTORE8 followed by MCOPY with
overlap in both directions and with zero size at maximum offsets. Independent
raw `evm2` replay checks full memory and the cleared stack at the next PC with
exactly enough gas, then checks out-of-gas one unit below. Replacing MCOPY with
POP loses its opcode proof and changes the concrete stack and memory.
Prefix reachability for arbitrary callers and whole-CFG/backend composition
remain open. Automatic window imports retain their 256-byte bound, and the
historical full-corpus coverage counts remain unchanged.

Scalar rewrites can also follow an identical memory prologue. The independent
block export must agree on that entire prologue and on the remaining suffix,
terminal and physical successor. `MemoryPrefix.charged` executes the shared
operations, including dynamic and expansion charges, stores and early faults.
Kernel-checked append/scalar lemmas bind the staged proof to one sequential
instruction execution. The concrete scalar operations must prove their costs
are fixed; an unverified static price cannot hide a dynamic EXP charge.

Equal-cost scalar rewrites preserve all gas budgets. Cheaper rewrites require
sufficient scalar gas after each successful prologue execution and an unchanged,
gas-insensitive continuation. A prologue fault is never assumed away. Symbolic
memory addresses, changed stores, changed continuations and code-image/call
observers remain unsupported. A scalar window missing caller/calldata inputs may
try this universal route; its requested height is recorded separately from the
theorem's arbitrary incoming stack. Actual counterexamples are never replaced.

Large call-free scalar MIR bodies have a compositional effect-tree route. The
independent Rust export supplies typed instructions and control edges. A trusted
renderer expands the acyclic CFG, resolves phis simultaneously and evaluates
scalar operations using the existing MIR word definitions. All other admitted
opcodes remain requests with their identity, ordered operands and result shape.
The proof quantifies every input and every request's result word. The theorem
`MIR.Effects.contextual` lifts tree equality to equality under every stateful
handler and terminal interpretation, including handlers that stop on a fault.
No storage-key separation, empty memory or successful effect is assumed.

This is an `independent-scalar-effect-tree` import and a
`compositional-effect-tree` proof, not a `universal-caller-state` certificate.
Unlike the pure scalar import certificate, it does not prove correspondence to
the direct SSA interpreter: the schema exporter and constructor renderer remain
trusted. Supplied acyclic internal calls expand with private arguments/locals
and shared request state. Normal returns resume the caller; frame-ending
outcomes do not. `MIR.Effects.interpret_resume` proves this continuation rule for
every handler, including handlers that fail. Allocation requests preserve size,
zeroing and checked-failure policy. Their replies are arbitrary word carriers,
without a successful allocation, freshness, validity or implicit FMP assumption.
Pointer offsets retain wrapping word arithmetic, not a provenance proof.

External calls, tail calls, layout queries, code-image reads, GAS sampling and
undefined operands are rejected, including unused instructions in callees.
Expansion is bounded to call depth 32, renderer nesting 128, 4,096 work units
and 256 KiB of generated text; exceeding a bound is unsupported. SSA phis remain
simultaneous. The supplied source model and this continuation renderer remain
trusted; there is no direct-interpreter or backend return-placement certificate.
Call imports record `independent-call-effect-tree`, their supplied function
count and allocation sites. Scalar steps are unpriced. SSTORE remains an
arbitrary request that may fail; changes to physical gas before its sentry are
not certified.
Negative regressions change effect values/order, omit a store and change a
terminal. A broken WETH width check also has a concrete kernel/native witness.
WETH's `DOMAIN_SEPARATOR` SCCP pair retains its allocating helper in
`examples/mir/domain-separator/`. The wrong helper length has a concrete
kernel/native witness; its memory fixture does not establish the universal
result.

An effectful EVM stack-prefix route retains memory/hash/log traffic without a
bounded memory projection. The independent complete block export and reflected
stack signatures supply its instructions. Scalar operations use the existing
checked stack semantics and fork cost table. Each effect requests its opcode,
consumed words and result shape. Handlers are arbitrary gas-independent state
transitions, with arbitrary replies, failures and complete dynamic charges.

`EVM.Effects.expansion_correct` relates that tree to instruction-by-instruction
charging. `EVM.Effects.resource` proves that lower scalar charges between the
same requests preserve every original success, including the complete stack,
live world and no less remaining gas. The generated entry theorem applies both
lemmas to the actual imported lists. All stack heights and words are quantified;
underflow and the 1024-word limit are retained, never sampled away.

The certificate is `universal-effectful-stack-prefix`. The remaining suffix,
terminal and physical successor must match. It requires a gas-insensitive
continuation and does not prove physical label placement or full-state handler
correspondence. The parser, schema mapping and concrete handler binding remain
trusted. Only memory/hash/log effects are admitted; calls, unpaired or dynamic
interior transfers, code/GAS observers and storage writes are excluded. Exact
gas is not silently replaced by refinement. Changed log arguments and increased scalar charges fail
validation. The reduced real Morpho pair is in `examples/evmir/log-stack/`; a
concrete broken-topic entry has matching Lean and native counterexamples.
Amsterdam's two-resource gas is rejected rather than projected onto one budget.

Adjacent static label PUSH/JUMPI pairs additionally return either the remaining
prefix's result or a taken label with its complete live stack. `guardCharged`
retains separate PUSH and JUMPI debits and the temporary label stack slot.
`guardCharged_eq` and the extended `expansion_correct` bind the interaction tree
to those sequential steps. All guard conditions are symbolic; neither their
outcomes nor incoming stack heights are sampled. The generated theorem compares
the exit as well as the world, stack and remaining gas.

The `universal-branching-effect-prefix` certificate quantifies a shared per-label
pair of physical PUSH/JUMPI charges. Logical label numbers are not byte offsets
and do not determine PUSH width or exclude PUSH0. The shared physical price and
relocation binding, unchanged target continuations and their gas insensitivity
remain explicit trusted boundaries. Unpaired transfers and missing labels are
rejected. `examples/evmir/decoder-branches/` reduces Morpho's real `block-cse`
pair; the tests also check a wrong store offset independently in Lean and Rust.

An additional `universal-post-precompile-suffix` certificate retains an exact
common prefix that contains GAS and recovery-precompile calls. The independent
block exporter supplies the entire prefix, including immediate operands; the
audit binds its hash and instruction count. An arbitrary shared executor
receives that same sequence on both sides. Its result carries either an
arbitrary halt outcome or the updated context, stack, gas and complete world.
No shared instruction is discarded or replaced by an entry-state assumption.

`EVM.Suffix.stopped` preserves every early prefix halt exactly, including any
failure and its observable state. `EVM.Suffix.resource` composes the successful
prefix with the checked suffix interaction refinement. Every original suffix
success retains its edge, full stack/world and no less gas. Stack faults and
temporary label slots remain in the suffix execution model. The scalar
predicate lemmas cover both equality outcomes over complete 256-bit words.

Admission permits only canonical `push 1; gas; staticcall` prefix calls. The
target-position and always-active recovery-precompile lemmas are kernel-checked.
Code-image observers, relocations and arbitrary external calls are rejected;
suffix handlers and the unchanged continuation must be gas-insensitive. The
shared prefix-executor binding and source renderer remain trusted, as do the
shared logical label prices. There is no full-state interpreter, physical
placement or whole-contract certificate. Exact gas and Amsterdam's two-resource
gas are rejected. Prefixes are limited to 256 operations and suffixes to the
existing 64-operation/32-word proof budget.

The real WETH pair binds all 103 common prefix instructions. The reduced pair
in `examples/evmir/post-precompile/` includes a concrete broken-predicate
counterexample independently checked by Lean and Rust. Negative regressions
change the prefix, call target or predicate; early prefix OOG also has a direct
exact-gas regression.

## Real-contract evaluation

Run `solar-tv/evaluate --limit 8 --timeout 10 --seed 0 --output DIR` with a
fresh directory. [evaluation.json](evaluation.json) pins source archives by
SHA-256. The contracts are Solady WETH, OpenZeppelin ERC20Mock and Morpho Blue.
The runner compiles their real import closures for Cancun, via IR, with the
optimizer enabled at 200 runs and metadata trailers disabled.

Each case has a normal compilation and an unchecked capture compilation. Their
ABI, creation bytecode and runtime bytecode outputs must match exactly. Capture
stores every changed region, including ones the hook already knows it cannot
verify. The deterministic sampler alternates layers and passes before taking a
second region from a group. Seeded hash ordering selects within each group;
successful checks receive no preference.

The prefix-only baseline, using the same selected IDs as the original 1/24 run, produced:

| Contract | Captured checks | Selected | Verified | Unsupported |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 329 | 8 | 2 | 6 |
| OpenZeppelin ERC20Mock | 372 | 8 | 1 | 7 |
| Morpho Blue | 1,515 | 8 | 0 | 8 |

All three output comparisons were identical. There were no counterexamples,
timeouts, inconclusive checks or errors among the 24 selected checks. The other
2,192 captured checks were not selected and have no verification claim. The
verified checks are an EVM IR tail-merge region in WETH, its `block-cse`
constant-push reuse before `LOG3`, and ERC20Mock's `peephole-early` stack cleanup
before a dynamic return. The first prefix is exact-gas; the second requires the
recorded gas-insensitive continuation. All three output fingerprints also match
the previous baseline. This small sample is a reproducible local coverage
measurement, not a whole-program soundness result or a broad
comparison with other validators. CI uses four checks per contract and retains
its own fingerprints, denominators, timings, reports and full input pairs.

### Exhaustive capture audit

A serial `evaluate --all --timeout 3` run at `6ce76b1bf6` on the pinned
Cancun inputs checked every captured region using compiler build `7828580d`.
The normal and capture builds produced identical ABI, creation bytecode and
runtime bytecode for each contract.

| Contract | Captured | Verified | Unsupported | Timeout |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 113 | 152 | 65 |
| OpenZeppelin ERC20Mock | 372 | 120 | 124 | 128 |
| Morpho Blue | 1,526 | 422 | 875 | 229 |
| Total | 2,228 | 655 | 1,151 | 422 |

There were no counterexamples, inconclusive results or tool errors. The
jump-chain certificates verified 57 EVM IR regions and 25 MIR functions.
EVM IR `cfg-simplify-early` and `compact-pushes` had the most unsupported
regions, with 175 and 103 respectively. MIR `lower-dispatch` and
`cfg-simplify` had the most timeouts, with 73 and 71 respectively. A timeout
reflects the three-second prover budget for this run.

The shared-tail extension verifies four previously unsupported Morpho
`cfg-simplify-early` captures (`bb431`, `bb435`, `bb439`, and `bb443`) in a
targeted recheck of the frozen pairs with a six-second budget. When two
paths reach one physical point in either graph, Lean checks the incoming
edges separately. Each route retains its own temporary stack bound.

### Full corpus audit on 2026-11-24

After the refill and stack-carried return commits, a fresh serial run at
`ade4f7d1c1` checked every capture with `evaluate --all --timeout 3 --seed 0`.
It used the existing `target` directory and the pinned Cancun inputs. The
compiler reports source revision `2eeb3bc839af4b5e4e6506710da234ecc0ac585e`,
built with Rust `1.101.0-nightly (92b5b8c87 2026-10-29)`, debug profile,
`mimalloc,tracing`. Lean is pinned to `leanprover/lean4:v4.34.1`. Independent
replay uses the `evm2` revision pinned in Cargo.lock,
`9b037449c846515624ff6afde739f2b764851446`.

The complete reports, logs, fixtures and capture pairs are retained locally in
`target/tv-full-20261124/`. The source archives are pinned in
[evaluation.json](evaluation.json).

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 170 | 122 | 38 | 0 |
| OpenZeppelin ERC20Mock | 372 | 200 | 84 | 88 | 0 |
| Morpho Blue | 1,526 | 613 | 723 | 190 | 0 |
| Total | 2,228 | 983 | 929 | 316 | 0 |

Failed counts combine counterexamples and tool errors. Inconclusive counts
are also zero. All three normal/capture comparisons preserve ABI, creation
bytecode and runtime bytecode exactly. Their input and output fingerprints
also match the older 2,228-capture audit. The fresh run verifies 328 more
captures than its 655 verified baseline. The validator semantics fingerprint
stayed fixed throughout the run. The frozen 24/24 sample has its own scope.

| Artifact | SHA-256 |
| --- | --- |
| Compiler binary | `f20bd5bfabaf2b7aa81422b6682d39f1a30a722be5b3424d8f8da8a0a988be0e` |
| Rust replay binary | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Validator semantics | `eb3f337232f4f4fb57f0871648b1888b3395dc68a984e0591d519e814ca74c51` |
| Evaluation manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Complete results.json | `3cc197b9b9d4ba52277906e62e25ce862479d9291ee77f87c3e2d4d245aa7372` |

Input hashes cover canonical standard-JSON inputs, including each import
closure and compiler settings. Output hashes cover the canonical contract
outputs containing ABI and creation/runtime bytecode.

| Contract | Input SHA-256 | Output SHA-256 |
| --- | --- | --- |
| Solady WETH | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `5e5fb3a0613c6ec21d8b61be398fc1ee325fcce75b144d13107356276d288213` |
| Morpho Blue | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `8ef2219d25d2b256dad76949a880ba655074bee6eb7f53bdf38e14381f43d8a0` |

The following totals retain every capture ID, including invocations that share
a module-level proof report. The three-second limit applies per prover
invocation, with the runner's separate checker wall-time limit. A timed-out
check has no positive verification claim.

| Layer and pass | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| evmir `block-cse` | 10 | 4 | 5 | 1 | 0 |
| evmir `block-layout` | 368 | 297 | 68 | 3 | 0 |
| evmir `cfg-simplify` | 7 | 5 | 2 | 0 | 0 |
| evmir `cfg-simplify-early` | 291 | 129 | 152 | 10 | 0 |
| evmir `compact-pushes` | 118 | 73 | 44 | 1 | 0 |
| evmir `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| evmir `dce` | 2 | 0 | 0 | 2 | 0 |
| evmir `inline-returns` | 14 | 7 | 6 | 1 | 0 |
| evmir `late-word` | 19 | 0 | 18 | 1 | 0 |
| evmir `loop-layout` | 29 | 27 | 2 | 0 | 0 |
| evmir `outline` | 7 | 1 | 6 | 0 | 0 |
| evmir `peephole-early` | 35 | 11 | 24 | 0 | 0 |
| evmir `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| evmir `reorder-pushes` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-normalize` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-reschedule` | 17 | 0 | 17 | 0 | 0 |
| evmir `tail-merge` | 49 | 46 | 3 | 0 | 0 |
| evmir `terminal-dedup` | 124 | 106 | 18 | 0 | 0 |
| mir `byte-run-loads` | 14 | 4 | 8 | 2 | 0 |
| mir `call-cleanup` | 1 | 0 | 0 | 1 | 0 |
| mir `cfg-simplify` | 144 | 118 | 0 | 26 | 0 |
| mir `check-elim` | 7 | 2 | 4 | 1 | 0 |
| mir `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| mir `cse` | 48 | 25 | 21 | 2 | 0 |
| mir `dce` | 86 | 10 | 59 | 17 | 0 |
| mir `dead-arg-elim` | 11 | 0 | 11 | 0 | 0 |
| mir `egraph` | 116 | 29 | 65 | 22 | 0 |
| mir `evm-inst-schedule` | 32 | 0 | 14 | 18 | 0 |
| mir `function-dce` | 3 | 0 | 0 | 3 | 0 |
| mir `indvar-simplify` | 2 | 0 | 2 | 0 | 0 |
| mir `inline` | 58 | 2 | 52 | 4 | 0 |
| mir `integer-cleanup` | 35 | 0 | 19 | 16 | 0 |
| mir `jump-threading` | 52 | 39 | 8 | 5 | 0 |
| mir `licm` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-abi` | 65 | 0 | 65 | 0 | 0 |
| mir `lower-abi-encode` | 16 | 0 | 16 | 0 | 0 |
| mir `lower-alloc` | 19 | 2 | 16 | 1 | 0 |
| mir `lower-arithmetic` | 16 | 0 | 11 | 5 | 0 |
| mir `lower-builtins` | 6 | 3 | 3 | 0 | 0 |
| mir `lower-checks` | 31 | 0 | 24 | 7 | 0 |
| mir `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| mir `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| mir `lower-immutables` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-integers` | 55 | 0 | 33 | 22 | 0 |
| mir `lower-mapping-slots` | 32 | 0 | 17 | 15 | 0 |
| mir `lower-memory-objects` | 27 | 1 | 26 | 0 | 0 |
| mir `lower-memory-zero` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-slices` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| mir `memory-dse` | 10 | 0 | 9 | 1 | 0 |
| mir `memory-dse-unread` | 1 | 0 | 1 | 0 | 0 |
| mir `merge-aborts` | 42 | 7 | 20 | 15 | 0 |
| mir `place-reads` | 33 | 0 | 17 | 16 | 0 |
| mir `sccp` | 12 | 7 | 2 | 3 | 0 |
| mir `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| mir `specialize` | 1 | 0 | 0 | 1 | 0 |
| mir `spell-width-tests` | 38 | 1 | 20 | 17 | 0 |
| mir `storage-dse` | 10 | 9 | 0 | 1 | 0 |
| mir `storage-promotion` | 12 | 12 | 0 | 0 | 0 |
| mir `word-sequence` | 6 | 0 | 5 | 1 | 0 |
| mir `word-sequence-early` | 1 | 0 | 1 | 0 | 0 |

The selected next coverage gap is EVM IR `cfg-simplify-early`, with 152
unsupported captures and ten timeouts. Its unsupported diagnostics comprise
102 entry-stack failures, 25 calldata reads, eight call-value reads, seven
escaping labels, five unpriced GAS observations, two storage reads, two
program-data pushes and one missing branch condition. These are the first
reported blockers, so removing one can expose another obligation.

The WETH `bb78` pair in `captures/evmirFALFVD/` is a representative entry-stack
failure. It starts with `DUP1; MLOAD` on an incoming pointer and continues
through hashing, storage and an external message. The chosen proof scope needs
a relation for reachable incoming stacks and private memory, with the ordered
stateful continuation preserved. The existing all-stack scalar/256-byte memory
projection cannot supply that relation. Supplying a guessed stack height or
memory address would introduce an assumption. MIR `lower-dispatch` separately
accounts for 73 timeouts under this budget.

The kernel checks the admitted region, structural and scenario obligations
named in each report. Independent replay confirms the refill snapshots and the
changed-return regression, including its output and storage difference.
Compiler parsing, source normalization, opcode mapping and backend placement
retain their documented trust boundaries. At this audit, general
ABI-to-bytecode composition, spilled return addresses, arbitrary
state/aliasing, and Amsterdam opcode pricing and settlement remained open.

### Targeted audit of early CFG and ABI lowering

The targeted audit uses the same pinned Cancun sources and a budget of 120
seconds per prover invocation. WETH and ERC20Mock completed in the original
run. Morpho's first large graph reached the stack-height stage and timed out.
The Morpho retry checks the same graph obligations in smaller Lean modules.
Each module imports the earlier proofs and the final theorem joins the ranges.

```sh
solar-tv/evaluate --all --pass cfg-simplify-early --pass lower-abi \
  --pass lower-dispatch --timeout 120 --seed 0 --output target/tv-three-pass-audit
solar-tv/evaluate --all --case morpho-blue --pass cfg-simplify-early \
  --pass lower-abi --pass lower-dispatch --timeout 120 --seed 0 \
  --output target/tv-three-pass-morpho
```

| Fingerprint | SHA-256 |
| --- | --- |
| Compiler | `64f563d6e8b2102f849dc69cb5fbea91179ce4a7c765c8205217da7c0d7c4b76` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| WETH and ERC20Mock checker | `ececd366c87b1d27c5030659d1681d7535f07b2a8b8cf72fdbf1bd4da897fb90` |
| Morpho retry checker | `29ceb5df18fc075aa269b85207ed93dd9b47a1899a9599e230411d472a94f8aa` |

| Selected pass | Captures | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| EVM IR `cfg-simplify-early` | 291 | 291 | 0 | 0 | 0 |
| MIR `lower-abi` | 65 | 14 | 51 | 0 | 0 |
| MIR `lower-dispatch` | 73 | 73 | 0 | 0 | 0 |
| Total | 429 | 378 | 51 | 0 | 0 |

The completed cases retain the same capture IDs and input/output fingerprints
as the full audit above. Normal and capture compilation agreed on ABI,
creation bytecode and runtime bytecode for each contract. All 291 early CFG
checks use physical-entry proofs. Three routed dispatch module proofs cover
all 73 dispatch records. The static ABI proof verifies four WETH wrappers,
four ERC20Mock wrappers and six Morpho wrappers.

Of the 51 unsupported ABI captures, 18 reach the direct MIR interpreter's
`GAS` restriction and 18 enter the static ABI prover without closing.
The other 15 need cyclic execution, larger or dynamic ABI layouts, constructor
or receive entry semantics, module-wide reasoning for added functions, or a
stronger typed execution proof. These counts follow the first reported
blocker for each capture.

Early EVM CFG simplification tries the physical-entry certificate before
checking individual edited blocks. The proof starts with the actual empty
operand stack and follows imported control flow, including stack-carried
continuations. The kernel checks action and interaction correspondence and
the temporary stack-growth obligations along every admitted path. The
evaluator credits a captured block through this route when both sides report
that label reachable. This is an unpriced scheduled EVM IR proof with the
existing source-import boundary.

For MIR `lower-abi`, a static selector-entry certificate compares the
original typed function behind an implicit ABI wrapper with the actual
lowered function. The implicit entry checks the head length, unsigned word
canonicality and wrapper-local nonpayable guard, then encodes the typed
results in ABI word order. The checker admits up to four static words at each
boundary. The theorem quantifies calldata with a
word-representable length, call value, block context and initial journal.
It starts from empty private memory and returndata. The kernel checks the
observable result of both direct MIR executions, including revert bytes,
accounts and logs. Compiler-validated ABI declarations and the typed
source renderer remain part of the import boundary. Dispatcher composition,
physical gas, backend placement and emitted bytecode are separate obligations.

The ABI wrapper regression also changes a returned word. The altered pair
loses its universal certificate, and direct execution of the original and
altered lowered MIR produces a counterexample confirmed by independent
Rust replay.

### Follow-up MIR ABI audit

The serial `evaluate --all --pass lower-abi --timeout 120 --seed 0` run
checked all 65 captures under `target/tv-lower-abi-followup/`.
It used checker fingerprint
`daa645951a48066b58b5badb357d032210d3999912d55c98250ba7caa15bf904`.
Compiler, replay, manifest, input, output and selected capture fingerprints
match the targeted audit above. Each contract's normal and capture
compilations agree on ABI, creation bytecode and runtime bytecode.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 10 | 7 | 0 | 0 |
| OpenZeppelin ERC20Mock | 4 | 9 | 0 | 0 |
| Morpho Blue | 10 | 25 | 0 | 0 |
| Total | 24 | 41 | 0 | 0 |

The ten new proofs cover WETH's deposit, receive, constructor, name, symbol
and domain separator, and Morpho's market, position, market parameters and
domain separator. The changed-return regression still produces matching
Lean and independent Rust observations for each side of the counterexample.

Of the 41 unsupported captures, 18 hit the direct MIR restriction on
`GAS`, and 14 reach the ABI entry prover without closing. Four require loop
invariants, three module rows need reasoning about newly added helpers,
one constructor needs argument decoding from staged memory, and one
internal body needs a stronger typed execution proof.

The ABI checker also compares argument-free constructor initializers at their
typed return boundary, and argument-free runtime entries returning one
memory bytes object. The bytes certificate starts with a fresh free-memory
pointer at 128. It reads the object's length and contents from the source
execution and checks the result against the actual lowered offset, length,
payload and zero padding. Full-word runtime immutable loads use arbitrary
shared relocation values for unchanged declarations.

Static output supports up to eight words. The kernel checks that narrowing
the high half of a shifted storage word preserves its zero-extended ABI
encoding. Guard-free void runtime wrappers can use an effect-tree proof.
Their implicit ABI adapter maps the typed empty return to empty success.
The resulting trees must agree on ordered requests and exits under every
shared effect handler, with internal caller continuations expanded from
both source inputs.

### Contextual MIR ABI composition

The contextual ABI checker compares the source's implicit static adapter
with the actual lowered wrapper. It checks the ordered length and canonical
word guards, the decoded arguments, and the scratch stores and exit used by
the public return adapter. Calldata and call value are universal inputs.
Storage and other admitted effects remain ordered requests. Lean proves that
the trees agree for every shared handler, including handlers that fail.

`GAS`, external code observations and messages retain their identities and
operands. The proof relates their positions in the request trace. Equality
of physical gas at those positions and correspondence to emitted bytecode
remain separate obligations. The compiler validates both MIR inputs and the
independent typed exporter supplies the rendered graphs.

For internal helpers, the checker expands the implicit memory boolean
decoder and the returndata-revert adapter. It keeps unchanged calls as
requests only when the kernel checks equality of their closed callee
tables. The compiler regression changes a `CALL` gas operand and requires
the contextual certificate to fail.

The constructor adapter checks the call-value guard, reads one staged ABI
word through the supplied argument-range and memory handlers, and compares
the initializer through its typed exit. Constant-size ABI scratch encodings
and immutable stores retain their ordered requests. The argument-free
variant also handles unchanged cyclic storage helpers. For a single memory
bytes result, the checker compares the pointer arriving at the implicit
encoder with the pointer used by the lowered scratch encode and its two
return projections. The encoder and exit are shared continuations.

The added-helper module row composes entry certificates only when every
constructor, selector, receive and fallback root is checked. The kernel
checks the source and target root tables and coverage of the declared roots.
The audit driver links entry reports by capture hashes, target fork and
checker fingerprint, and records a hash of each linked report. The composed
certificate carries the premises of its entry proofs. The regression also
checks that omitting an entry certificate leaves the module unsupported.

The strict serial `evaluate --all --require-verified --pass lower-abi
--timeout 120 --seed 0` run checked the same 65 capture IDs under
`target/tv-lower-abi-composed-roots/`.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 17 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 13 | 0 | 0 | 0 |
| Morpho Blue | 20 | 15 | 0 | 0 |
| Total | 50 | 15 | 0 | 0 |

The checker fingerprint was
`4a014f71e67dce434dba5d6344e2a541b40810e0e409f1d2c9d2f70d6baf9471`.
Compiler, independent replay, input, output and selected capture hashes
match the earlier targeted audit. ABI, creation bytecode and runtime
bytecode match for normal and capture compilations of each contract.
The gate exited with status 1 because 15 captures remained unsupported.
The direct checker first reports the `GAS` boundary for 13 of these.
The other two are a cyclic word-array entry and the Morpho module row.

### Aggregate MIR ABI composition

The runtime adapter checks flat memory tuples, static calldata tuples and
dynamic calldata bytes. It compares the ordered tuple allocation and
stores, the dynamic offset and length checks, and the resulting typed
arguments. Scratch encodings retain their layout and operands, including
the pointer and length projections of dynamic encodings. The projection
proofs also relate defined MIR product fields to the static return words.

For a larger wrapper, the kernel checks unchanged closed callee tables
and proves rewritten callees independently before reusing their call
observations. The entry certificate compares the order and arguments of
those calls without expanding their bodies into the caller's proof. The
composed certificates carry the contextual state and gas premises.

For the word-array entry, the kernel compares the actual decoder with the
implicit bounds and slice adapter. The logical CFG simulation then checks
the loop and its live values at every work bound. Both sides use the same
word-array return encoder. Changing the array bounds in the regression
causes the entry to lose its certificate.

The strict serial run completed with exit status 0 under
`target/tv-lower-abi-complete/`. It used `--all --require-verified --pass
lower-abi --timeout 120 --seed 0` and checked the same 65 capture IDs.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 17 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 13 | 0 | 0 | 0 |
| Morpho Blue | 35 | 0 | 0 | 0 |
| Total | 65 | 0 | 0 | 0 |

Every verified result carries kernel evidence. The three module rows
compose 16, 12 and 29 entry certificates respectively. The audit checked
the recorded hashes of the captures and linked proofs. Normal and
capture-enabled compiler outputs agree on ABI, creation bytecode and
runtime bytecode for each contract. The input and output fingerprints
match the full corpus reports.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `64f563d6e8b2102f849dc69cb5fbea91179ce4a7c765c8205217da7c0d7c4b76` |
| Rust replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Checker on Lean 4.34.1 | `97ef03f3821ac6a1a96e78236bc4e91ee2eebafc48825f540bd0579cb64253e8` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |

Independent Rust replay agrees with the changed-return regression's
counterexample. The proof boundary still includes the typed MIR importer
and the entry-specific state and gas premises. Exact physical gas and
correspondence from these MIR proofs to emitted bytecode remain open.

### Full corpus after ABI entry coverage

A serial `evaluate --all --timeout 3 --seed 0` run at `b6218f55e5`
checked every capture under `target/tv-full-post-abi/`. All 2,228 capture
IDs and the input and output fingerprints match the earlier full audit.
ABI, creation bytecode and runtime bytecode also match between the normal
and capture compilations. The three-second budget is the same as in that
full audit. The targeted ABI and dispatch gates use a larger budget.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `64f563d6e8b2102f849dc69cb5fbea91179ce4a7c765c8205217da7c0d7c4b76` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Checker on Lean 4.34.1 | `97ef03f3821ac6a1a96e78236bc4e91ee2eebafc48825f540bd0579cb64253e8` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Complete results.json | `965ca9cbd071c8cd71e4891fcbfd43b4421fa61cce93d9dfacc7d829027fcf0e` |

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 186 | 99 | 44 | 1 |
| OpenZeppelin ERC20Mock | 372 | 213 | 71 | 88 | 0 |
| Morpho Blue | 1,526 | 660 | 674 | 192 | 0 |
| Total | 2,228 | 1,059 | 844 | 324 | 1 |

| Layer and pass | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| evmir `block-cse` | 10 | 3 | 5 | 2 | 0 |
| evmir `block-layout` | 368 | 299 | 68 | 1 | 0 |
| evmir `cfg-simplify` | 7 | 5 | 2 | 0 | 0 |
| evmir `cfg-simplify-early` | 291 | 132 | 151 | 8 | 0 |
| evmir `compact-pushes` | 118 | 73 | 44 | 1 | 0 |
| evmir `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| evmir `dce` | 2 | 0 | 0 | 2 | 0 |
| evmir `inline-returns` | 14 | 7 | 6 | 1 | 0 |
| evmir `late-word` | 19 | 0 | 18 | 1 | 0 |
| evmir `loop-layout` | 29 | 27 | 2 | 0 | 0 |
| evmir `outline` | 7 | 1 | 6 | 0 | 0 |
| evmir `peephole-early` | 35 | 11 | 24 | 0 | 0 |
| evmir `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| evmir `reorder-pushes` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-normalize` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-reschedule` | 17 | 0 | 17 | 0 | 0 |
| evmir `tail-merge` | 49 | 45 | 3 | 1 | 0 |
| evmir `terminal-dedup` | 124 | 106 | 18 | 0 | 0 |
| mir `byte-run-loads` | 14 | 4 | 8 | 2 | 0 |
| mir `call-cleanup` | 1 | 0 | 0 | 1 | 0 |
| mir `cfg-simplify` | 144 | 121 | 0 | 23 | 0 |
| mir `check-elim` | 7 | 2 | 4 | 1 | 0 |
| mir `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| mir `cse` | 48 | 25 | 21 | 2 | 0 |
| mir `dce` | 86 | 13 | 53 | 20 | 0 |
| mir `dead-arg-elim` | 11 | 0 | 11 | 0 | 0 |
| mir `egraph` | 116 | 35 | 58 | 23 | 0 |
| mir `evm-inst-schedule` | 32 | 0 | 13 | 18 | 1 |
| mir `function-dce` | 3 | 0 | 0 | 3 | 0 |
| mir `indvar-simplify` | 2 | 0 | 2 | 0 | 0 |
| mir `inline` | 58 | 2 | 52 | 4 | 0 |
| mir `integer-cleanup` | 35 | 0 | 19 | 16 | 0 |
| mir `jump-threading` | 52 | 41 | 6 | 5 | 0 |
| mir `licm` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-abi` | 65 | 57 | 2 | 6 | 0 |
| mir `lower-abi-encode` | 16 | 0 | 16 | 0 | 0 |
| mir `lower-alloc` | 19 | 2 | 16 | 1 | 0 |
| mir `lower-arithmetic` | 16 | 0 | 11 | 5 | 0 |
| mir `lower-builtins` | 6 | 3 | 3 | 0 | 0 |
| mir `lower-checks` | 31 | 0 | 24 | 7 | 0 |
| mir `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| mir `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| mir `lower-immutables` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-integers` | 55 | 0 | 33 | 22 | 0 |
| mir `lower-mapping-slots` | 32 | 0 | 17 | 15 | 0 |
| mir `lower-memory-objects` | 27 | 1 | 26 | 0 | 0 |
| mir `lower-memory-zero` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-slices` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| mir `memory-dse` | 10 | 0 | 9 | 1 | 0 |
| mir `memory-dse-unread` | 1 | 0 | 1 | 0 | 0 |
| mir `merge-aborts` | 42 | 7 | 18 | 17 | 0 |
| mir `place-reads` | 33 | 0 | 16 | 17 | 0 |
| mir `sccp` | 12 | 7 | 2 | 3 | 0 |
| mir `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| mir `specialize` | 1 | 0 | 0 | 1 | 0 |
| mir `spell-width-tests` | 38 | 1 | 19 | 18 | 0 |
| mir `storage-dse` | 10 | 10 | 0 | 0 | 0 |
| mir `storage-promotion` | 12 | 12 | 0 | 0 | 0 |
| mir `word-sequence` | 6 | 1 | 4 | 1 | 0 |
| mir `word-sequence-early` | 1 | 0 | 1 | 0 | 0 |

The original report preserves one OS permission error on WETH's
`evm-inst-schedule` capture for `DOMAIN_SEPARATOR`. A separate retry of
the same pair at three seconds timed out. There were zero counterexamples.
The full run verified 76 more captures than the previous full audit.
All 16 `lower-abi-encode` captures were unsupported at this checkpoint.

### Strict ABI encoder audit

The serial gate `evaluate --all --require-verified --pass lower-abi-encode
--timeout 120 --seed 0` verified all 16 captures. The check IDs, before and
after capture hashes, and compiler input and output fingerprints match the
full audit above. Normal and validating compilations match on ABI and
creation and runtime bytecode for all three contracts.

The same strict command after the DCE update again verified 16 of 16 with
the same capture IDs, raw hashes and compiler inputs and outputs.
`target/tv-lower-abi-encode-current/results.json` has SHA-256
`f9f513d0b8b7f79d1b88bdcd11de32ab7674f4145bfb5955ec5c4eca82ae2ad4`.
The checker fingerprint is
`dd1a9d4018c2f81eaa651d974e91d04f7149b95921bac94cc29e32fbfd346b90`.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 0 | 0 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 2 | 2 | 0 | 0 | 0 |
| Morpho Blue | 14 | 14 | 0 | 0 | 0 |
| Total | 16 | 16 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `64f563d6e8b2102f849dc69cb5fbea91179ce4a7c765c8205217da7c0d7c4b76` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Checker on Lean 4.34.1 | `3c067323175dbddd52323f07be4f388587a769ad9a1bed7039451a07b9adfa95` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| `target/tv-lower-abi-encode-verified/results.json` | `5b3111737159e4ec801692944c967aa1fa5f2ece0a5ffe59546ac5ebfd7a5371` |

Thirteen checks compare ordered effects in the selected typed MIR function
and its direct call closure. The kernel checks the allocation or scratch
pointer, selector stores, static words and loaded tuple fields, and the
head, padding, length and calldata copy of the dynamic callback. Equal
requests preserve the responses and failures of a shared handler. The proof
checks rewritten encoder helpers separately and binds unchanged closed
callee bodies on both sides.

The other three checks compare terminal returndata for two byte strings and
one word array. The kernel checks the incoming control flow and its effects
at every logical work bound. It interprets the actual lowered return suffix
against the copying encoder's byte model, including offsets, length, overlap
and padding. The cut requires the same journal, a live length header, an
object with room for its preceding word, and bounded memory with disjoint
scratch. The final frame discards its private memory.

Independent Rust replay confirms the normal callback and dirty-padding
examples agree across lowering. Moving the callback's calldata source and
changing the zero-copy padding store both lose verification and produce
matching Lean and Rust counterexamples. The automatic proofs rely on the
typed importer and the stated semantic adapters. Exact physical gas and
correspondence to the emitted instructions remain open.

### Strict integer lowering audit

The serial gate `evaluate --all --require-verified --pass lower-integers
--timeout 120 --seed 0` verified all 55 captures within 6.2 seconds each.
Every capture ID and before and after hash matches the full audit above.
The compiler, replay executable, manifest and compiler input and output
fingerprints also match. Normal and validating compilations produced the
same ABI and creation and runtime bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 10 | 10 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 11 | 11 | 0 | 0 | 0 |
| Morpho Blue | 34 | 34 | 0 | 0 | 0 |
| Total | 55 | 55 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `3bd6acfc3e3fffb7f86e876ed5ecaf9641957760b4904f335eb8e3f1b9794848` |
| `target/tv-lower-integers-verified/results.json` | `e48b8f13e3554c03ab164af87f8299dca34024d3ddabbd7576e1e280368d5302` |

The kernel checks contextual effect equality after zero-extending each
narrow source argument into its corresponding target word. At normal
function returns, the target's entire word is compared with the widened
source value. The fixed-width mask lemma covers every input word, and the
one-bit lemma preserves the normalized branch predicate. Address reads,
the heap floor and ordered message and GAS actions use the same logical
context on each side.

Forty-nine certificates expand the acyclic call closure. The other six
check every body in that closure separately. The callers compare call IDs,
full argument words and returned values at the related signatures. A
mutated result mask in a widened callee loses verification and independent
Rust replay agrees with Lean on the resulting return difference.
The proof uses the typed importer and the stated entry relation. Physical
frame placement and instruction gas remain separate obligations.

### Strict storage slot lowering audit

The serial gate `evaluate --all --require-verified --pass lower-mapping-slots
--timeout 120 --seed 0` verified all 32 captures. The capture IDs, before and
after hashes and compiler input and output fingerprints match the full audit
above. The compiler, Rust replay and manifest fingerprints also match.
Normal and validating compilations produced identical ABI and bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 0 | 0 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 7 | 7 | 0 | 0 | 0 |
| Morpho Blue | 25 | 25 | 0 | 0 | 0 |
| Total | 32 | 32 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `0b824cd105d9b84b3d835995b3bb5395e541ced997d324f15e3b2949154b41ae` |
| `target/tv-lower-mapping-slots-verified/results.json` | `db9c716daef075a7f874809f134bbe85425758a358d23078fd0986770efd8280` |

Lean relates the semantic array data slot and fixed-width mapping slot to
their one or two scratch stores followed by Keccak. The theorem preserves
the hash input, the returned slot, active memory extent, scratch bytes and
the rest of the frame for arbitrary aligned byte memory within 64 KiB.
It holds for an arbitrary shared hash function. The graph certificate
checks the expanded source against the imported target operations, including
write addresses, sizes and live operands through loops. Eighteen checks
compose direct calls using the checked callee graphs. The work bound counts
logical actions after expanding the source hashing operations.

Independent Rust replay agrees with Lean after cutting a two-word hash down
to one word. The modified pair loses the automatic proof. The certificate
uses the typed importer and the memory-domain premises above. Dynamic byte
keys, physical gas and bytecode placement remain outside this audit.

### Strict memory object lowering audit

The serial gate `evaluate --all --require-verified --pass lower-memory-objects
--timeout 120 --seed 0` verified all 27 captures. The check IDs and before and
after IR hashes match the full audit. All three contracts produced identical
ABI and creation and runtime bytecode with and without validation.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 3 | 3 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 5 | 5 | 0 | 0 | 0 |
| Morpho Blue | 19 | 19 | 0 | 0 | 0 |
| Total | 27 | 27 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `22f58cb27f23dbc4caeeeaa43f0972c6e43e15cfa8a9e9529a525fe34e6d13ec` |
| `target/tv-lower-memory-objects-complete/results.json` | `9b6f3b8f0e97d535050fcf66aae18d7903a1c180c4eb324544c914d81fc52fa6` |

The kernel checks that full-word pointer addition and the explicit word
addition compute the same address. The carrier proofs check casts and
chained offsets through every path, including loops with simultaneous phi
inputs. Both sides preserve the subsequent memory requests, allocation
requests, state effects and control transfers under shared handlers.
The certificate checks the selected function and separate reachable bodies
at their existing typed interfaces. Physical pointer validity, stack
placement and gas remain separate obligations. The compiler's return-memory
annotation is excluded from this MIR execution projection.

Independent Rust replay agrees with Lean on a different returned word
after changing a load's offset. The mutated pair loses the automatic
proof. The fixtures keep both access ranges inside the same active memory.

The combined strict gate for ABI encoding, integer lowering, storage slots
and memory objects verifies 130 of 130 captures with the same budget. All
four pass counts and original capture hashes match their individual gates.
The combined run records 13 WETH, 25 ERC20Mock and 92 Morpho Blue proofs.
There are zero unsupported, timed out or failed checks. The compiler and
independent replay hashes match the full audit above.

| Combined gate artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `9fc27e920f57d5f4e64caa76ece59c3b0ca68396f91712adb0322b732c2a76f4` |
| `target/tv-four-mir-gates-final/results.json` | `cc3e6f1f89b5e5427d213254ec03b89c71845787b422c5ddcda1289bbe8335df` |

### Strict checked arithmetic and slice audit

The combined serial gate verifies all 147 captures for six MIR passes
at 120 seconds per prover invocation. Capture IDs and before and after
hashes match the full audit. All three contracts produce identical ABI
and creation and runtime bytecode with and without validation. The
compiler, replay executable and corpus manifest fingerprints match the
full audit above.

| Pass | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| `lower-abi-encode` | 16 | 16 | 0 | 0 | 0 |
| `lower-arithmetic` | 16 | 16 | 0 | 0 | 0 |
| `lower-integers` | 55 | 55 | 0 | 0 | 0 |
| `lower-mapping-slots` | 32 | 32 | 0 | 0 | 0 |
| `lower-memory-objects` | 27 | 27 | 0 | 0 | 0 |
| `lower-slices` | 1 | 1 | 0 | 0 | 0 |
| Total | 147 | 147 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `17166f34154c43450e929b514beed14f6749d2bc7a4b6670151f5168c3855856` |
| `target/tv-six-mir-gates-final/results.json` | `170db1919b90d505f2a5aa128650d2f9aa166f3b0459d5fb6b9a07265eac92fb` |

The arithmetic proof covers unsigned addition and subtraction at 128
and 256 bits and unsigned multiplication and division at 256 bits.
The kernel checks the overflow and zero tests against the semantic
operations, including the quotient test after a wrapped multiplication.
The panic staging proof preserves exact failure bytes for codes 0x11
and 0x12 in aligned byte memory within the 64 KiB model. The graph
certificate compares ordered actions, failure branches and callee
bindings after expanding the source operations.

The slice proof checks that projecting either field of a defined typed
construction yields its original operand. The ERC20Mock storage path
retains those values across loops, shared blocks and direct calls.
Independent Rust replay agrees with Lean on a changed arithmetic
panic code and a changed value after slice projection. Both regressions
lose the automatic proof. These checks use the trusted typed importer
and action binding. Physical execution cost and backend placement
remain separate obligations.

### Strict conditional check audit

The serial gate `evaluate --all --require-verified --pass lower-checks
--timeout 120 --seed 0` verifies all 31 pinned captures. Raw capture IDs,
before and after MIR hashes, compiler and replay binaries, manifest and
contract input and output fingerprints match the full audit. Normal and
capture compilations match on ABI and creation and runtime bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 0 | 0 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 6 | 6 | 0 | 0 | 0 |
| Morpho Blue | 25 | 25 | 0 | 0 | 0 |
| Total | 31 | 31 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `b34c97623e605bce13e0711317efce9f57be5b0107d6aed58a5e5b4492e84c8e` |
| `target/tv-lower-checks-verified/results.json` | `de06f1b47bb14dfe2921e0ea6d85bebc35e1d52920504c0d8bff07597ce8b761` |

[LowerChecks.lean](SolarTV/MIR/Transforms/LowerChecks.lean) checks the
passing branch and the exact bytes of empty reverts, panic `0x41`,
short `Error(string)` payloads and custom errors with one or three
static word fields. The custom-error proof compares the direct encoder
at the free-memory pointer with the lowered stores at scratch addresses.
The source cursor and payload extent must fit the 64 KiB memory model.
Failure discards private frame memory. The checks use defined operands
and the compiler's default revert-string mode.

The kernel compares the normalized graphs and composes the direct
calls, including the module capture that adds the private `revert_error`
helper. The helper must have the checked body and interface, and the
independent typed module export must retain the same external roots.
The importer, source guard expansion and action binding remain trusted.
The proof compares unpriced MIR behavior under shared effect handlers.

Independent Rust replay agrees with Lean before and after lowering.
Changing the short-string helper's length store or a custom-error word
loses the automatic proof and produces a replayed revert-data difference.

The combined serial run repeats the six MIR gates above and adds
`lower-checks`. All 178 captures verify at the same 120-second budget,
including 16 of 16 ABI encoder captures. It checks 13 Solady WETH, 33
ERC20Mock and 132 Morpho Blue captures. The checker and input fingerprints
match this audit, and the combined capture IDs and MIR hashes match the
full audit. The SHA-256 of `target/tv-seven-mir-gates-final/results.json`
is `7fe555908533a7fd3c937931daa51008ae9cd65345fee7a105dffa0e32542de1`.

The live `-Zsolar-tv` hook also routes the added helper to the module
checker. The MIR hook regression produces two kernel-verified records
and identical MIR output. A separate Solidity run for `Check.checked`
produces kernel-verified function and module records and preserves ABI
and creation and runtime bytecode. Its compiler, input and output
fingerprints are saved in
`target/tv-lower-checks-dev/live-contract/summary.json`.

### Strict memory-zero audit

The serial `lower-memory-zero` gate verifies the sole pinned capture in
Morpho Blue's `extSloads`. The capture ID, before and after MIR hashes,
and all three contracts' input and output fingerprints match the full
audit. Normal and capture compilations match on ABI and both bytecode
outputs with the rebuilt compiler.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `b9ff216a511be165ff8187ca3469d741f087977f59d71d6745f7d0494e26e753` |
| Checker on Lean 4.34.1 | `474d2ab7a1236e5397f27490d9216b640647446a5620a888ba72d5125a228fba` |
| `target/tv-lower-memory-zero-verified/results.json` | `289fbbc69e0c5108edec620ebc3d2a6040219e72d2721bb82f56379f55ee5838` |

The kernel checks that copying from `CALLDATASIZE` writes the requested
number of zeros and preserves the memory expansion and bytes outside
the destination. The calldata length must fit the word representation.
It also checks the 32-byte fast path using a zero word store. The typed
CFG certificate binds the full-width destination carrier, count and
live values through the surrounding loop. The importer and unpriced
effect handlers retain the same scope as the other MIR graph proofs.
Copying from offset zero instead produces a matching Lean and Rust
counterexample with nonzero calldata.

### Strict allocation lowering audit

The serial gate at 120 seconds per prover invocation verifies **19 of 19**
`lower-alloc` captures. The same run verifies all 31 `lower-checks`, 16
`lower-abi-encode`, and one `lower-memory-zero` capture, for 67 of 67.
Capture IDs and before and after MIR hashes match the full audit. The
normal and capture compilations match on ABI and both bytecode outputs,
and the three contracts' input and output fingerprints match that audit.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 1 | 1 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 2 | 2 | 0 | 0 | 0 |
| Morpho Blue | 16 | 16 | 0 | 0 | 0 |
| Total for `lower-alloc` | 19 | 19 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `bc8f77555ef879823f0560ec38bd0faf2791940ad0a213be36edfe491996e49b` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `41d31b1a81f24705c85ff982ba630c473c7628541ef9fa598dc372b08f202bc9` |
| `target/tv-lower-alloc-final/results.json` | `3f0181b00233a5bc2ef72a405fbb76f1713e9c7a66eed5b935649c00e58a5ce1` |

The kernel checks the FMP slot read, wrapping and uint64 limit tests,
successful cursor store, optional zero fill and exact `Panic(0x41)` bytes.
The shared checked allocation helper has a direct interpreter certificate
for its returned pointer and shared memory, including the one-result return
convention. The module certificate covers 48 functions with the same public
bindings and composes the procedure table after checking it in nine serial
Lean modules. The live compiler also checks the added helper. The prior
allocation-prefix, fresh-heap and effect-tree cases retain their certificates.

The graph proof uses aligned memory within the 64 KiB model. An infallible
reservation requires a valid source cursor bump. A substituted heap floor
requires the named placement to equal the live FMP in an active slot at
the allocation. Creation and dispatch activations are excluded from that
substitution. The typed exporter, source expansion and action binding
remain trusted. Establishing the heap-floor premise from the ABI entry
and emitted layout and pricing the physical execution are separate tasks.

The 42 focused tests exercise the live checker, retain the rejected
heap-floor substitutions and replay the uint64-limit and wrapping failures.
Changing the shared helper's panic code loses the proof and produces
matching Lean and Rust revert-data counterexamples in both failure cases.

### Strict builtin lowering audit

The serial gate at 120 seconds per prover invocation verifies all six
`lower-builtins` captures and rechecks all 16 `lower-abi-encode` captures.
Each check uses the capture ID and before and after MIR hashes from the
full audit. The three pinned inputs and compiler output fingerprints match
that audit. Normal and capture compilations produce identical ABI and
creation and runtime bytecode for each contract.

| Pass | Solady WETH | OpenZeppelin ERC20Mock | Morpho Blue | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `lower-builtins` | 0/0 | 3/3 | 3/3 | 6 | 0 | 0 | 0 |
| `lower-abi-encode` | 0/0 | 2/2 | 14/14 | 16 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `c46f7750f47a89de784bdecbb707853a4b3b540143a6a256c5097652c4f5cdaa` |
| `target/tv-lower-builtins-final/results.json` | `5161da37e0fbb53d945f5e1b249e21ad7002994f9f9888926d40df093d419763` |

The storage-byte load theorem checks arbitrary headers, the rounded extent
and its overflow guard, checked allocation, short payload masking, and the
long loop's unsigned guard, index advance and memory offsets. It preserves
the returned pointer, live frame and warm slots on success, and checks the
exact malformed-header panic bytes. The module certificate compares the
resolved caller table and both replaced function signatures. The two
replacement equations compose in any shared context using those logical
frame effects. The only added function is the private clear helper, whose
body and call binding match the writer expansion. The live hook checks
that module path and preserves emitted MIR.

The linked certificate uses unpriced MIR effects, at most 64 KiB of active
memory and 2048 words per storage loop, and sufficient logical work and call
depth. It trusts the typed exporter, constructor renderer and association
between the exact SSA shapes and their operational projections. A changed
phi initializer, loop stride, panic code or retained caller binding loses
this proof. Independent Rust replay and the kernel agree on the altered
stride's returned word and memory counterexample. The Morpho checks cover
the two local builtin rewrites and the priced emitted CALL continuation,
at its reported boundary.

### Pinned egraph scalar reuse audit

Two serial runs of `evaluate --all --pass egraph --timeout 10 --seed 0`
checked the same 116 MIR captures. The capture IDs and both source hashes
match the full audit above. The compiler and all three input fingerprints
match between runs. Normal and capture compilations produce identical ABI
and creation and runtime bytecode for each contract.

| Contract | Selected | Baseline verified | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 16 | 5 | 11 | 4 | 1 | 0 |
| OpenZeppelin ERC20Mock | 15 | 7 | 15 | 0 | 0 | 0 |
| Morpho Blue | 85 | 25 | 49 | 33 | 3 | 0 |
| Total | 116 | 37 | 75 | 37 | 4 | 0 |

The baseline had 72 unsupported and seven timed-out checks. Each of its
37 verified checks still verifies. The 38 new checks all use the scalar
reuse certificate.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `56498749949e5d9ecb65329db5ddfc0a3e720c85fffe21c522ed209131d58556` |
| `target/tv-egraph-baseline/results.json` | `25169a148dce391a0e37a04e60e3240a6bd7736627b73ef011e0e75242d37cdf` |
| `target/tv-egraph-scalar-reuse/results.json` | `232ef90e9b0962722019b2c06409ba4eb755e70e6e1bf90c060fa36bccb7dbf7` |

The kernel checks the cast, mask, shift and predicate identities, plus
edge-closure witnesses showing that a reused definition dominates its
cross-block use. The graph certificate checks ordered actions and live
operands after normalizing total scalar definitions and uniform phis.
CALLER is fixed per activation. GAS, message calls and mutable state
operations retain their requests and their shared responses. The checker
trusts the validated SSA export and the bindings from the original
instructions to the scalar and action projections. It makes a logical
MIR claim under defined typed values and shared handlers.

The regression compiles a real `egraph` rewrite with cross-block CALLER
reuse and a live GAS sample. Replacing that sample with a constant loses
the certificate. Using the same fixed reply on both sides lets Lean and
the independent Rust interpreter replay a changed storage slot. The 32
focused tests also cover CFG, dead SSA and builtin lowering.

The remaining captures include rewritten call operands, removed
returndata extent checks and additional scalar range and predicate
obligations. Pricing the GAS sample and binding those effects to the
emitted instructions remain open.

### Complete pinned egraph audit

The serial gate `evaluate --all --require-verified --pass egraph --timeout 15
--seed 0` verifies all 116 MIR captures. The capture IDs, both MIR hashes,
and compiler input and output fingerprints match the preceding egraph audit
and the full audit. Normal and capture runs again produce identical ABI,
creation bytecode, and runtime bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 16 | 16 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 15 | 15 | 0 | 0 | 0 |
| Morpho Blue | 85 | 85 | 0 | 0 | 0 |
| Total | 116 | 116 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |
| Checker on Lean 4.34.1 | `a2a4c7597f7b1dea8c6481dc9b29e0c24ab8fdfb6bd7f2892f8b80684d98974e` |
| `target/tv-egraph-final/results.json` | `ebb6ffee0d7978a8a7d108b8559971d667ecba4d63d15304cda4cac91391796e` |

The kernel checked 105 typed control-flow certificates, five ABI-context
effect proofs, three compositional effect trees, and three universal
caller-state proofs. The control-flow certificates compose normalized
predicate, slice, offset and packed-word identities with the retained
actions. Six larger Morpho procedure tables are checked in serial Lean
modules.

The raw message proof preserves `CALL`, `CALLCODE`, `DELEGATECALL` and
`STATICCALL` behavior when a destination is replaced by its low 160 bits
or an offset is erased from an empty memory range. Ten captures use the
target-width projection, and WETH `withdraw` uses both empty range
projections. The `CODESIZE` value can be discarded when the code image is
defined and the value is dead. Nine captures check removed returndata
extent guards under a live return-buffer length below `2^255`.

The compiler parse, SSA export and source-to-action projection remain
trusted. The logical MIR certificates retain the order of GAS and child
effects under shared replies. The local message lemma compares the
modeled budget and child execution for the same supplied GAS sample.
Physical GAS correspondence before the sample, ABI entry and backend
mapping remain separate obligations.

A live `egraph` regression confirms the typed operand and return-extent
rewrite. Giving the output range a nonzero size or changing the rounding
constant loses the certificate. With a fixed GAS reply, the independent
Rust interpreter confirms equal observations on the compiler pair for a
target word with dirty high bits. The nonempty output mutation changes
the observed memory.

### Complete pinned MIR DCE audit

The serial gate `evaluate --all --pass dce --pass egraph --timeout 15
--seed 0` verifies every MIR DCE capture and rechecks all 116 MIR egraph
captures. Both groups match the full audit's capture IDs, raw before and after
hashes, and compiler input and output fingerprints. Normal and capture runs
agree on ABI, creation bytecode, and runtime bytecode.

| Contract | MIR DCE | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 25 | 25 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 5 | 5 | 0 | 0 | 0 |
| Morpho Blue | 56 | 56 | 0 | 0 | 0 |
| Total | 86 | 86 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |
| Checker at corpus run on Lean 4.34.1 | `6024c1ca8ae810802d75cd4b9f5e6c10731b4213b5d9b689637adc237f6ee4e1` |
| `target/tv-dce-final/results.json` | `74974dffb0c36828faeac8f15d76f9cbd4608ff8717cffb8101817fc0942aa9d` |

The kernel checked 68 typed control-flow certificates, five slice projection
proofs, four compositional effect trees, four universal caller-state proofs,
four cyclic dead SSA simulations, and one ABI-context effect proof. Typed
calldata word reads and size use the immutable input of the activation.
Product insertion only updates its typed result, including construction
starting from an undefined product. The two WETH hook pairs use identical
void bodies that return at entry. With defined typed arguments and sufficient
depth and logical work, the checked callee steps restore the exact caller
frame. The structural importer binds the operands and the callee bodies.

For Morpho Blue's `createMarket`, the unique predecessor ends in a raw CALL
with a 32-byte output at offset zero. Lean checks that any continuing CALL
activates the output word, including when the child supplies fewer bytes.
The retained returndata size check can still revert. In aligned memory up
to 64 KiB the dead load cannot expand memory. The Rust replay regression
observes `MSIZE = 32` with or without the load when a child returns no bytes.
Setting the call's output size to zero removes the certificate and produces
different replay results, 32 before DCE and 0 after it.

These action proofs use defined SSA inputs and a trusted typed projection.
Physical gas and the connection to executable ABI and backend state remain
separate obligations. After the corpus run, the checker added the calldata,
empty-call and active-memory premises to its audit records and formatted
the Python sources. Serial rechecks of `permit`, `withdraw`, and
`createMarket` produced the same proof correspondence with these premises
recorded. Those rechecks used the checker fingerprint
`dd1a9d4018c2f81eaa651d974e91d04f7149b95921bac94cc29e32fbfd346b90`.

### Pinned EVM IR DCE audit

The same serial run selected two EVM IR DCE captures. Lean checked WETH's
terminal deletion of two POPs at a proved minimum incoming height of three.
Morpho Blue's corresponding three-POP deletion timed out at 15 seconds.
A serial retry at 120 seconds per Lean invocation checked the exact same
capture hashes. Lean proved that at least four words reach the cut and that
both suffixes reach STOP with equal modeled observations in the unpriced
scope. Across the two checks and the retry, both captures verified.

The retry report `target/tv-dce-final/morpho-stop-retry.json` has SHA-256
`c33cdd542ea4e028abaa9248d8915379fe6868b6a1935a661633c2a7437efd46`.
It uses the checker fingerprint
`64a3310b4680b56db7ca88296dc726e6f076ea708d12339287e07d7b1954e734`.

### Pinned MIR CSE audit

The serial gate `evaluate --all --pass cse --timeout 15 --seed 0` checked
all 48 pinned MIR captures before and after the state-read extension.
Both runs matched the full audit's capture IDs, raw before and after hashes,
and input and output fingerprints. Normal and capture runs agreed on
ABI, creation bytecode and runtime bytecode.

| Contract | Selected | Baseline verified | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 4 | 4 | 4 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 6 | 5 | 6 | 0 | 0 | 0 |
| Morpho Blue | 38 | 17 | 35 | 3 | 0 | 0 |
| Total | 48 | 26 | 45 | 3 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |
| Checker on Lean 4.34.1 | `f538017c18693711f3bb143a6777dd716450ba829f207c9361c341139f0022b2` |
| `target/tv-cse-baseline/results.json` | `cae63a664f47630c018c00d577881979b22968c6368de67c30a620312fc429ce` |
| `target/tv-cse-verified/results.json` | `0c0bd7726a0e9af4cddde241daf2450cf3406f981393f691de3b51d5a2d7e34f` |

For each reused read, the kernel checks that every incoming path in the
instruction graph passes the producer and then preserves the fact. The
certificate checks backward closure through diamonds and backedges.
Semantic lemmas establish active memory words after successful MLOAD or
MSTORE, preserve their value across expansion and disjoint byte writes,
and prove that rereading a warm storage slot keeps the world unchanged.
Words at distinct offsets from the same modular storage base are distinct.
Repeated mapping computation uses identical hash input and the same
scratch bytes at offset zero.

Of the 19 newly verified captures, 14 use storage read reuse, 13 use mapping
scratch reuse, and 11 use memory word reuse. These categories can overlap.
The checker derives direct-callee summaries by scanning paths that can
return to the caller. The proof of scalar return publication preserves
memory in that summary. The typed Rust exporter and the binding from raw
actions to their abstract footprints remain trusted. Memory is aligned and
bounded by 64 KiB. The certificates use unpriced MIR and shared action
replies.

The independent Rust regression retains the same result when one branch
writes the adjacent slot. Changing that branch to overwrite the cached
slot loses the certificate and returns 19 in the original and 0 in the
rewritten function. The three remaining captures are Morpho Blue's
`createMarket`, `setAuthorizationWithSig`, and `_accrueInterest`. They
need a live heap invariant connecting the free-memory pointer and
allocated objects before the checker can establish disjoint writes.

A separate heap probe replays a store through the current free-memory
pointer followed by a load from an older allocation. Both versions return
7 with an initial pointer of 128. With a pointer of zero, the older object
overwrites the reserved pointer word and the original returns 17 while the
forwarded version returns 7. Local Lean lemmas check that a continuing
allocation publishes its nonwrapping end and that a disjoint byte store
preserves the published word. The initial CSE gate leaves cursor propagation
through those captures unproved.

### Strict initialized-heap CSE audit

The strict serial gate `evaluate --all --require-verified --valid-heap
--pass cse --timeout 15 --seed 0` verifies all 48 pinned captures. The
capture IDs, raw before and after hashes, input fingerprints and compiler
outputs match the full audit and preceding CSE gate. The normal and capture
runs again agree on ABI, creation bytecode and runtime bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 4 | 4 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 6 | 6 | 0 | 0 | 0 |
| Morpho Blue | 38 | 38 | 0 | 0 | 0 |
| Total | 48 | 48 | 0 | 0 | 0 |

The compiler, launcher, replay binary, manifest and input hashes are those
in the preceding CSE audit. The checker on Lean 4.34.1 has fingerprint
`fe88a17abd058390bd248f24b207efb57af87575699befe742fb216b6100e670`.
`target/tv-cse-heap-final/results.json` has SHA-256
`7ba1f7f8b3cd103a530f2bc3730ee032b08c9acdc1065997c61e78a863d8b720`.

The three certificates for `createMarket`, `setAuthorizationWithSig`, and
`_accrueInterest` use `kernel-checked-valid-heap-read-reuse`. At the selected
logical MIR entry, aligned memory up to 64 KiB covers the cursor at byte 64.
The initial free-memory pointer lies between 128 and the uint64 maximum.
Lean checks cursor offsets along all admitted edges and proves the result
and exact cursor word of a successful nonzeroing allocation. A normal
return with a typed scalar or pointer can compose a cursor summary.
The `createMarket` decoder advances its caller's cursor by 160 bytes and
returns the old cursor. The kernel checks that continuing raw messages
preserve active words outside the output range in caller memory.

The trusted typed exporter binds transfers, summaries and operands to
the source effects. The heap analysis covers acyclic bodies and forgets
a cursor when its incoming paths cannot establish a common offset.
The initialized-heap contract applies to the selected logical MIR entry.
The `createMarket` cut below binds the resumed ABI wrapper. The other
activations and pricing the rest of the emitted execution remain open.

The independent regression returns 7 on both sides with an initial pointer
of 128. With a pointer of zero it returns 17 before reuse and 7 after
reuse. Redirecting a write to the old allocation produces the same
difference at a valid pointer of 128 and loses the certificate even with
`--valid-heap`.

### Metered Morpho heap entry cuts

The `heap-entry` command checks the exact pinned Morpho runtime image,
SHA-256 `d2c1c3d7bb22df8c2e0e9853f10f2657af1c547028e7287b0452a9943a23cd2e`.
Lean checks each emitted dispatch instruction from PC zero to the FMP
store, including the selector read, calldata length checks, jump targets,
stack words and exact debit. The store writes 288 to bytes 64 through
95 and establishes the initialized-heap contract from the emitted frame.
The proofs quantify calldata with the stated selector and minimum length
below `2^256`, zero call value, and arbitrary initial journal.

| Public route | Selector | Minimum bytes | Instructions | Gas | Cut PC |
| --- | --- | ---: | ---: | ---: | ---: |
| `createMarket` | `0x8c1358a2` | 164 | 61 | 250 | 1442 |
| `setAuthorizationWithSig` | `0x8069218f` | 260 | 47 | 191 | 6639 |
| `accrueInterest` | `0x151c1ade` | 164 | 47 | 185 | 1442 |

Independent Rust replay reached the matching cut with zero gas remaining
at each exact budget, and ran out of gas one unit below each budget.
Lean also checks the rollback result for every smaller budget.
Changing the shared store immediate from 288 to 256 rejects the original
certificate at the same PC. Lean and Rust confirm the changed floor at
the same 250-gas boundary when the check requests 256 explicitly.

The command reports both the initialized cursor and the requested fresh
heap extent. The kernel checks the byte-image binding and selector path
through the terminal store. The independent replay proposes the path and
checks both gas boundaries. Reports in `target/tv-routed-heap/` use checker
fingerprint `b79a2d0e1111bcf0c4acd44820fc64689886f6e37db09dd3bd0659742bad7a81`.

| Route report | SHA-256 |
| --- | --- |
| `createMarket.json` | `caea1fa51c591ff42fc9bd2f82c618de86e6127586efe16fccb1aa0170b6b745` |
| `setAuthorizationWithSig.json` | `c4dd078660f3334926ac5e6e6f7d929c1417f0123319959f158653c9e0f00d6f` |
| `accrueInterest.json` | `fd6ad8b98610f920055177d76f5773ab1083b98bb4e305314c40caed99ce5ca3` |
| `changed-floor.json` | `978e7b1adce8cd7d22dfb11c608c72fdc736e5cb605890cbb5ceb71a41e250ef` |

The entry-cut proofs establish the physical heap producer. The decoder
and `createMarket` wrapper checks below extend that boundary. The internal
`_accrueInterest` activation and the emitted suffix remain open.

### Emitted Morpho decoder cuts

Standalone certificates extend the three heap-entry paths through their
five fixed calldata words on the same pinned runtime. In each case the
terminal memory is nine words `[0, 0, 288, 0, w0, w1, w2, w3, w4]`. The
proofs assume the matching selector, zero call value, and the preceding
route's calldata length bounds. The two market routes assume that the
first four words fit in 160 bits. The authorization route assumes that
the first two words fit in 160 bits and that the third word is 0 or 1.
The initial journal is arbitrary. Lean checks that the journal and
returndata are unchanged at the cut.

| Public route | Instructions | Gas | Cut PC |
| --- | ---: | ---: | ---: |
| `createMarket` | 110 | 448 | 1872 |
| `setAuthorizationWithSig` | 92 | 365 | 6698 |
| `accrueInterest` | 96 | 383 | 7111 |

Lean checks the exact debit and rollback for every smaller budget. Rust
independently reached each cut with nonzero calldata words and zero gas
remaining at the exact budget, and ran out of gas one unit below it. The
market paths also check the stack-carried return to the two distinct
continuations and the live object pointer of 128. Changing the store
address immediate at PC 1466 from 160 to 192 made its original Lean byte
binding false. Rust reached the same cut with bytes 160 through 191 zero
instead of the second calldata word. Lean also independently rejected the
original heap-pointer certificate against the changed immediate at PC 1436.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `DecodercreateMarket.lean` | `20875ae98668ff817e7eee920540ff1854a576fce2eeb74cdd8f86945eaf4bc3` |
| `DecodersetAuthorizationWithSig.lean` | `07f1683475281512052411761b1341a8444ba7a5451cb6a75f3c47d46cad7c44` |
| `DecoderaccrueInterest.lean` | `f8281aa740623d9dc71c429ba266f4b1872a592aedccf8de2c7b9b8ea280e17f` |
| `decoded-market-replay.json` | `33403861aa989d54defcef6bd412714333f8a0e0c5bbb955d17e200ac8532dae` |

The independently exported `decode_calldata_type` helper in both sides of
the `createMarket` CSE capture has SHA-256
`6cb35e8703c38b45648ce47e815bdfd27a9eacabe82f853f70d5aee43c3c907e`.
The direct MIR interpreter starts this helper with `[0, 0, 128]` in
memory. Lean checks its 160-byte allocation, canonicality checks and
stores. The result returns pointer 128 and preserves the journal.
`MarketDecoderAgreement.lean` in the same directory has SHA-256
`7547de8627e9a20c54821a2d96464d0bdba8cc7bccec0c102da510371f4cba4e`.
It checks that the actual `createMarket` bytecode reaches PC 1872 with
the same byte memory and with the MIR result pointer at the top of its
stack. The theorem uses the typed MIR export and a separate logical heap
initialization premise.

### Resuming the Morpho `createMarket` wrapper

Lean checks the `createMarket` selector in the exported routing table and
both complete 46-function MIR tables from the actual CSE capture. The
direct interpreter reaches block 1, instruction 1 after 35 transitions
on both sides. The certificate checks the saved caller and the ordinary
internal return, which puts pointer 128 in SSA local 3. The new
`MIR.State.Prefix` theorem composes those transitions with ordinary MIR
execution for every remaining work budget. Finalization still uses the
original frame as the rollback checkpoint.

The emitted runtime reaches PC 1872 with the same private memory and
returndata, the same journal, and the returned pointer on top of the
operand stack. The bytecode certificate charges 448 gas. The proof uses
the canonical market calldata premises above and initializes the logical
wrapper's memory with `[0, 0, 128]`. The MIR configuration must expose the
five prefix opcodes, admit an internal call, and leave the helper's scalar
return unplaced. The remaining configuration and execution work are left
open for the continuation.

Rust independently executed the captured MIR decoder on both sides. The
returned pointer and all 288 active memory bytes match the emitted EVM
probe for the same input. Changing the decoder allocation from 160 to
192 bytes changes the MIR heap pointer from 288 to 320. The original
binding rejects the independently exported changed helper. Correspondence
after the resumed wrapper and the other public and internal entries
remains open.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketWrapperFull.lean` | `683e2024c8cf9a145a99ff23ed3fb7ae2efa434d817eaccdd1840c537c0c3ae9` |
| `MarketWrapperBytecode.lean` | `38887dc699d7a960f9172cc6f1e89d6617ce4790cace228a31d08b48e2b4b350` |
| `mir-decoder-native.json` | `3fa71a237ba72898db874748ad5b826f4e51ce4d6a2c34ba7ec52197cd61f502` |

### First Morpho storage read from ABI entry

Lean composes the selected `createMarket` route with both typed MIR wrappers
from the CSE capture and the emitted bytecode from PC zero. The MIR cut is
after 43 transitions. The emitted cut is PC 1901 after 132 instructions.
The cuts agree on active memory, the journal with the slot warmed, and the
storage word in MIR local 14 and on top of the EVM stack.

The emitted prefix costs 603 gas before the storage charge, so the cut
requires 703 gas when warm or 2,703 when cold. For every smaller budget,
Lean checks out-of-gas with the initial journal restored, given sufficient
model work to execute the prefix. The MIR proof retains the decoder's
entry memory and scalar return-placement premises. Both sides use the
canonical calldata and zero-value conditions of the decoder certificate.

Independent Rust execution confirms the same slot and value on both MIR
sides, the emitted stack and memory at each exact gas threshold, and
out-of-gas one unit below each threshold. Correspondence past this cut
remains open.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketFirstReadEVM.lean` | `ff909fac33d51e4337ba04ce1c2b03c60085b97c6ef8a53830c0f60a0bd32f38` |
| `MarketFirstReadMIR.lean` | `46cbb98e08348f8be463ff1493e902c3e6602f9adc53cf92e1509a55b9366e95` |
| `MarketFirstReadAgreement.lean` | `827c2126831c037f67fd38f022d7d03a011a4cad485273b6ae79324de3ae90df` |
| `market-first-read-native.json` | `4ffb062549c4cf028cb72dff2d58311553f7ae50eae9be44ba567d3842f75b52` |

### Morpho disabled-IRM revert from ABI entry

When the low byte of the IRM storage word is zero, Lean composes the
first-read cut with the error branch. Both MIR wrappers call the error
helper and revert after 54 transitions. The emitted runtime executes from
PC zero to the revert after 158 instructions. The three runs have the same
100-byte `Error("IRM not enabled")` payload and restore the initial journal.
The theorem retains the decoder's canonical calldata, zero-value call,
logical entry memory and scalar return-placement premises.

The complete emitted path requires 785 gas for a warm IRM slot or 2,785
for a cold slot. Lean checks the exact leftover gas for every funded
call and out-of-gas with the original journal for every smaller budget,
given sufficient model work. Independent Rust replay checked both MIR
wrappers and the emitted bytes at each threshold, with surplus gas, and
one unit below the threshold. Changing the final character of the error
string changes the Rust replay and violates the original checked PUSH
immediate. The enabled-IRM and later success paths remain open.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketRejectEVM.lean` | `64ab84a12eb5dc297ece8232295f80aaa7b21665ea14602c2e2b42db994d0916` |
| `MarketRejectMIR.lean` | `4ea2b77e40faf839976dfebea89fccd3285a1e4cf703206fd6b122eb218da620` |
| `MarketRejectAgreement.lean` | `3244e3a6b6c812e907c008814d0cf1d7bfbe507596439484c5988715abd46f23` |
| `MarketRejectChangedPush.lean` | `eda4742336ff058bb69ce83e4796fcea0764ed1ffc2a6402e2ca1c3a982be8c6` |
| `market-reject-native.json` | `baf0cb269fca31909af722acf506f99686f48c7a3f620a7450cccfe069f30132` |

### Morpho permission and market-status reads

When the IRM and LLTV permission bytes are nonzero, Lean advances both
captured `createMarket` wrappers to their market-status read. The cut is
after 58 MIR transitions and 169 emitted instructions, at PC 1952.
Both MIR cuts agree with the emitted cut on active memory, the journal
with all three slots warmed, and the market-status word. The certificate
retains the canonical calldata, zero-value, entry-memory and scalar
return-placement premises of the earlier cuts.

The emitted path costs 796 gas plus three Cancun storage read charges.
Warmth is determined against the journal at each read, so the proof also
applies when slot keys coincide. Lean checks rollback for every budget
that cannot pay the full prefix. Independent Rust replay confirms the
read keys and values and the full active memory, using a direct MIR
probe after the third completed `SLOAD`. For the fixture's distinct
slots, the emitted replay confirms all eight warm and cold combinations
at the exact threshold and one gas unit short.

Changing the emitted slot offset at PC 1947 from 2 to 3 breaks the checked
PUSH immediate. Rust independently observes a different slot and value
at PC 1952. The theorem ends before the branch on the market-status word.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketPermissionsEVM.lean` | `d57bb2253afc7fb21e4e60bf3d6126709404cbbebea947d018dde4fd5170e6f7` |
| `MarketPermissionsMIR.lean` | `01069bae1855f79e1f52ede12a18eea7d26199d33ef3d07928c126d67ab1cc30` |
| `MarketPermissionsAgreement.lean` | `670ab47b104eb41f684625a1a8a8c9318e59f08edd6211cbe19f1dae06c9c744` |
| `MarketPermissionsChangedPush.lean` | `71f0c623b339a183e7c7cc14047a51b2e10c126009f69e2a0f3d8d2257ecd584` |
| `market-permissions-native.json` | `40c83716cb28322e6feed80d2d1cb29314311f2a7055dcd8fffec7707ff89a71` |

The independent Rust replay also exercises the complete successful route
with an enabled zero IRM address, an enabled LLTV, an uncreated market and
timestamp 91. Both MIR wrappers and the emitted runtime agree on the
successful output, persistent storage and event after six stores. The
emitted path succeeds at 103,466 gas with all slots initially cold. One
unit less rolls back every write and the event. The replay record
`target/tv-routed-heap/market-no-irm-native.json` has SHA-256
`53becec60ed0b7321d86930cfa0463112c44318e8537f540772a22f7b80b10e3`.

### First Morpho market write from ABI entry

Lean advances the permission cut through the first timestamp store.
Both MIR wrappers reach the cut after 68 transitions. The emitted path
reaches PC 1978 after 191 instructions. The worlds and active memories
agree there. The check uses a writable fresh transaction journal, a
zero low 128-bit market timestamp, and timestamp 1 in both block
contexts, with the earlier permission and decoder premises.

The kernel equates the emitted XOR sequence with the MIR mask and OR.
Both retain the upper fee bits and write the new low timestamp bits at
the checked market slot. The emitted path spends 862 gas plus the three
read charges and the warm store charge. The warm store costs 20,000 for
a zero prior word or 2,900 for a nonzero prior word. The kernel checks
the admitted store, zero refund change, and rollback for every budget
below the full prefix charge.

Independent Rust replay confirms the slot and value before the store,
the emitted cut at 27,162 or 10,062 gas for the two initially cold
fixtures, and rollback one unit below either threshold. This prefix ends
immediately after the timestamp store.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketPackedStore.lean` | `1a3a8ab075f8c40ac2f0ead4b1041fa1954223df9d2061e371fc1e4607ec2b47` |
| `MarketBeforeFirstStoreEVM.lean` | `fe01e01ff7e6c28824c9f0a9b2fcd4683808ecfd905e9bef111e2aceb75b71ef` |
| `MarketFirstStoreEVM.lean` | `e16cbc06059489d904cb9897fb8dfd493457e0e6f648af1115e80cdb3d782568` |
| `MarketFirstStoreMIR.lean` | `f2b4d80e88f040a6c95550651c7c8a3ea77cd7e1189ab82a0bbfc0ab9c24422d` |
| `MarketFirstStoreAgreement.lean` | `b284d0d0e882a91ecfe3522850422c8d0ea7a1b21e401b245a495185e44ab7cf` |
| `market-first-write-native.json` | `e5404db26eb75b5f42da80497f6d2c76c7f4bc676a5ab0fb87991b3f6ee72187` |

### Morpho market creation with zero IRM

The kernel follows the same captured `createMarket` wrappers through the
remaining five stores, `CreateMarket` event, and successful halt when
the IRM address is zero. The complete path takes 120 and 118 typed MIR
transitions and 312 emitted instructions, from ABI entry at PC 0 through
`STOP` at PC 2162. The proof carries the existing canonical calldata,
placement, writable fresh journal, enabled IRM and LLTV, uncreated market,
and timestamp 1 premises.

The MIR wrappers produce the same terminal result. On success they agree
with the emitted execution on empty return data and the finalized journal
after projecting away the EVM refund field. The emitted result retains
the exact gas remainder and refund, using the current and original slot
values and warmth at each store. The kernel checks every incoming gas
balance. A budget below the admission threshold, including any SSTORE
sentry check, restores the original journal and discards the event.

Independent Rust replay of both MIR wrappers and the emitted image
confirms six completed stores and the event with the same timestamp 1.
The initially cold fixture succeeds at 103,466 gas with zero gas
remaining. At 103,465 it restores the initial storage and emits no event.
The nonzero-IRM child call and its gas and rollback behavior remain open.

The generated proof sources and replay are in the existing target
directory. From `target/tv-routed-heap`, `shasum -a 256 -c
market-success-sha256.txt` checks the continuation sources, emitted image,
and independent replay inputs and outputs. The parent certificates are
fingerprinted above. The joined theorems use `propext`, `Classical.choice`,
and `Quot.sound`.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketSuccessAgreement.lean` | `c042b97faa4f3c636ce2b0a5b364bfad92d0acce778a1a71ded83d8366641c0a` |
| `MarketSuccessFromDispatch.lean` | `ef11b106c0a0d45e810d6b093025e7eebf7355cf8fd2394289bf5aa94bb5416f` |
| `market-success-native.json` | `624d08fdda4ebd9726021e6c7b2a6f1dc29f75cb304c7214f12786b0796480e9` |
| `market-success-sha256.txt` | `22c8debe9cdcb947e86fd7cc0277ccc68ae644e8f8cdf0ffe67e67891386f5b4` |

### Morpho market creation with an IRM call

Lean checks the emitted mask, immediate, and taken jump from PC 2156
to the child-call branch at PC 2239. The branch costs 16 gas and preserves
the journal at that cut. At the later call boundary, the kernel checks
that `GAS` at PC 2457 spends two gas and places the remaining budget on
the stack for `CALL` at PC 2458. An EIP-150 lemma equates the forwarded
budgets whenever the other request covers all available gas after the
call charges. This check starts at the respective emitted cuts.

Both imported typed wrappers read `GAS` earlier, before preparing the
child calldata. A structural check covers the whole entry body, including
phi and terminator operands, and finds exactly one use of the sampled
SSA value in each wrapper. It is the gas operand of the same raw `CALL`.
The composition still needs to relate the two caller gas checkpoints,
the calldata and output area, and the effects of the child continuation
for arbitrary environments. The concrete composition below supplies the
gas inputs at these checkpoints.

Independent Rust replay of the emitted image checks the 356-byte call
input and zero value at the physical cut. A stateful IRM fixture commits
its storage write together with the market creation and event when the
child returns a word. A second fixture writes and reverts, restoring the
parent and child storage and discarding the event. The first fixture
succeeds at 153,384 gas and rolls back at 153,383.

| Artifact in `target/tv-routed-heap/` | SHA-256 |
| --- | --- |
| `MarketIrmBranch.lean` | `7bb236b5d6fc5614a9e2c95e6267cdcbf3bd15bfaf98c74f65a6372dfddee79f` |
| `MarketIrmGas.lean` | `8409e04af84ef1970d512c31579c31725921240b1491dea664d9fd3b40a7004a` |
| `MarketIrmMirShape.lean` | `f1af77ebfd5f8f809c4df31ff61178224ab6654739eba3f4231ec3ccb0f957ea` |
| `market-child-native.json` | `4345ec79b9e5a919c0315b33ee1f6baec691e22447dfca364e0fd5bd2fa03ab6` |
| `replay-market-child.py` | `b4044ea5d7f22f139eca71df03d4e32ec710be9fc293900cbef38ace9e9e2cff` |

#### Composed IRM invocations

The kernel follows the full emitted image from ABI entry at PC 0 through
the `CALL` boundary to the terminal result. The checked trace supplies
the pre-`GAS` sample and the parent budget immediately before the call to
both typed `mirEE6CAo` captures. The typed transitions consume both records
in order and execute the child bytecode for admitted calls. The proof
compares the finalized accounts, logs, completion and return data, and
equates the parent gas immediately after the child. The emitted trace
separately checks the exact exit gas and refund.

Independent Rust replay reparses the original MIR for each capture. It
uses the emitted probe for the gas inputs and requires the sample at the
scheduled function, block and instruction in each capture. A missing,
misplaced or unused sample produces an unsupported replay. The Rust runs
agree on the terminal effects and the returned CALL budget.

| Fixture | Root gas | Result | Gas left at exit |
| --- | ---: | --- | ---: |
| Child writes and returns a word | 500,000 | Success with the parent event and child write | 346,930 |
| Child checks all 356 calldata bytes before writing | 500,000 | Success with the parent event and child write | 346,575 |
| Child writes and reverts with `0xdeadbeef` | 500,000 | Revert with the payload and full rollback | 346,932 |
| Same successful child at its admission boundary | 153,384 | Success | 314 |
| Same child with one less gas | 153,383 | Child failure, followed by parent revert and rollback | 321 |
| Parent reaches `CALL` with zero gas | 128,312 | Parent out of gas with full rollback | 0 |

The unpaid call consumes the GAS sample and checks that the MIR caller
rejects the CALL budget. Both interpreters report an empty returned gas
ledger because no child ran.

These proofs use the pinned Cancun runtime, concrete accounts and calldata,
timestamp 1, explicit MIR entry memory, and bounded traces. The general
state and gas relation, and reentry into a MIR root whose runtime is
unknown to the logical interpreter, remain open.

The image theorem checks all 8,463 bytes against the runtime used for
Rust replay. The six joined invocation theorems use `propext` and
`Quot.sound`. The calldata-checking fixture used a 6 GiB Lean worker limit.
`target/tv-routed-heap/market-irm-trace-sha256.txt` fingerprints 366 proof
sources, captures and replay artifacts. From that directory, run `shasum
-a 256 -c market-irm-trace-sha256.txt` to check the recorded inputs and
outputs.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Independent Rust replay | `afd4d44b1a2d91c975b6bca3dc1fb6531bf48d8d3750bf4c114ec6071afa1c7a` |
| Emitted runtime bytes | `d2c1c3d7bb22df8c2e0e9853f10f2657af1c547028e7287b0452a9943a23cd2e` |
| `MarketIrmImage.lean` | `334e6a559c24fca158a98926529a90aa04e14a6399c9ea3af094bf5718a6c1d6` |
| `market-irm-trace-sha256.txt` | `8e9b168974c1d51b53f323d22b316a0b45a5cb7c1114722397828db7ca8c0b8b` |

### Decoded set-code fee settlement

For decoded Prague and Osaka set-code envelopes, Lean executes the
message against the prepared authorization state, then applies the
refund cap and calldata floor. It reimburses the sender and credits the
beneficiary using the effective price less the base fee. The signed
authorization state survives message rollback. The outer signer and
explicit initial world are supplied by the fixture.

The pinned Rust transaction handler independently checks total spend,
capped refund, floor, charged receipt gas, the gas breakdown and the two
committed balances. The nonzero-fee revert case spends 55,604 gas and
earns a capped refund of 11,120, with the calldata floor setting the
receipt to 45,000. The tests also cover sender and beneficiary aliasing
and a successful value transfer.

### Amsterdam dynamic-fee calls and block gas

The Amsterdam model starts from decoded EIP-1559 call and creation envelopes
with supplied outer signers and persistent accounts. It checks sender
nonce and funds,
chain ID, fees, the execution gas cap and intrinsic and floor gas. Value
transfer, EIP-7708 logs, new-account state reservations and one-level code
delegation execute from the transaction checkpoint. The message runs through
the Amsterdam transaction interpreter or a top-level precompile using the
pinned registry's Osaka tariff. A failed message restores its own checkpoint while
retaining the sender nonce increment and settling the paid fees. The kernel
proves the root halt consumes restored execution gas and a root revert
discards the child's refund.

The pinned `evm2` EIP-1559 handler independently executes each message. The
kernel checks exact agreement on admission, outcome and return bytes, selected
account nonces, balances, code and storage, and the logs. It compares the
pre-refund gas spend, capped refund, floor, receipt gas and both block gas
components. The regressions cover a cold slot with a 97,920 state charge,
restoration to zero capped by the receipt floor, value and slot rollback,
warm and cold delegate access, and identity precompile success and exhaustion.
A value transfer to a new account succeeds with 204,600 gas and exhausts the
budget one gas below it.

Block fixtures carry the preceding committed accounts into a fresh journal for
each message. The Lean admission check caps the requested execution component
at 2^24 and uses the full request for state gas. The kernel proves that each
capacity is required separately and that a transaction whose resulting charges
respect its request preserves the header limit. The pinned block runner's
inclusion policy is reproduced over independent `evm2` transaction results.
The two-transaction fixture's header gas is 97,920 and its cumulative receipt
gas is 142,130. Boundary tests check both admission limits one gas below their
threshold and preserve fee balances and nonces across a reverted message.

Top-level creation derives the address from the supplied signer and its
pre-increment nonce. It includes the initcode intrinsic and floor charges,
conditionally reserves the account, and uses the same formation and deposit
model as nested creation. The kernel and pinned Rust agree on the created
address, deposited code, value transfer, logs and fee settlement.
The one-byte runtime deploys at 209,265 gas. At 209,264 gas the deposit fails
and releases the account reservation, while the sender nonce increment and
fees remain. A reverting constructor rolls back its slot and value transfer.
A block fixture deploys and then calls the new contract and checks both gas
counters and cumulative receipt gas. The serial transaction suite passed
all 40 tests. See `target/tv-m4-creation-tests.log`.

### Amsterdam opcode pricing and nested frames

The transaction interpreter derives access and call charges from actual
bytecode. Account reads charge 100 warm or 3,000 cold execution gas.
`EXTCODESIZE` and `EXTCODECOPY` pay another 100 for the code read and inspect
the authority's bytes. Execution resolves a delegation designator once and
charges the resolved account separately. Warmth established at the caller
boundary survives a reverted child. Warmth established inside the child
rolls back with its other journal effects.

Before entering `CALL`, `CALLCODE`, `DELEGATECALL` or `STATICCALL`, the
interpreter expands input and output memory, charges account and value
costs, and handles any new-account state reservation. The EIP-150 cap uses
the execution balance after a reservation can spill. The child receives
fresh memory, its own signed ledger, the inherited reservoir and the
forwarded execution gas plus any value stipend. The kernel proves the
split preserves the parent's rollback checkpoint and establishes the
child's inherited checkpoint. Success merges the child's spill and
ledger. Revert returns its unused execution gas including restored spill.
Halt burns the child's execution budget. Both failures restore the
child journal and release an upfront reservation that did not commit.

`CREATE` and `CREATE2` charge for input, memory and address derivation,
reserve the new account, and execute initcode with the same frame rules.
The creator's nonce increment survives a constructor revert. Deployed
code costs 1,530 state gas per byte plus execution gas for hashing.
`SELFDESTRUCT` prices beneficiary access and any account creation. It
preserves existing accounts under EIP-6780 and applies Amsterdam's
balance-only finalization to destroyed accounts created in the same
transaction. Transient storage is cleared at the transaction boundary.

The kernel and the pinned `evm2` interpreter (`9b037449c846515624ff6afde739f2b764851446`)
agree on the raw frame outputs, accounts, logs, refunds and split gas
meters. The regressions exercise execution-only forwarding, warm and
cold account reads, delegation rollback, a child with a negative state
ledger after a grandchild reverts, reservation spill and out-of-funds
refund, CREATE and CREATE2 success and revert, and a failed code deposit.
Child precompile execution and SELFDESTRUCT are checked at their execution
thresholds and one gas below. The nested EIP-1559 fixture
compares fee settlement and the block fixture checks transient lifetime
across nested calls in consecutive transactions.

The composed CALL-to-CREATE2 regression gives the constructor a reservoir
that spills its new-slot charge into execution gas. Clearing the slot
repays the spill before the one-byte code deposit. A warm creator saves
2,900 execution gas while preserving the outcome and state charge. A
constructor halt or a later creator revert leaves no deployment and
restores the reservoir. The revert also restores the creator's nonce.
Lean and Rust agreed in all four cases. See
`target/tv-m4-nested-create-focused.log`.

The full Lean library built successfully. The serial transaction suite
passed 36 tests and 43 subtests. The split, revert, halt and child-resume
theorems report only `propext` and `Quot.sound`.

These transaction certificates use concrete caller and block fixtures. The EIP-1559
checker uses up to 512 steps per transaction, gas limits below 2^32 and up
to 16 messages per block fixture. The outer signer, opcode schema, and the
host fixture renderer are inputs. Other transaction envelopes, consensus
header checks and block commitments are described below.

### Amsterdam split-gas pair validation

The explicit-world checker assembles both EVM IR inputs and executes both
images through the Amsterdam evaluator. The world supplies initial
execution gas, reservoir, accounts, calldata and block context. For a MIR
entry the presence of `reservoir` selects compiled entry execution. Its
certificate applies to the emitted images under the compiler lowering
assumption. Direct typed MIR execution without a reservoir remains unpriced.

Lean checks persistent effects, completion, and output under the chosen
policy. Exact mode also checks the refund and all four meter fields.
Refinement protects funded behavior and refunds, both remaining pools, and
their net state charge and spill. Failed model computations cannot prove
either mode. Each tested image is replayed in the pinned Rust evaluator
with the same split budgets, and its full observation is checked.

The EIP-8024 decoder handles the immediate and stack bounds for `DUPN`,
`SWAPN` and `EXCHANGE`. It charges execution gas before the stack action
and advances PC by two on success. Reserved encodings fault on execution.
The existing jump table preserves targets following a reserved encoding.
Pinned replay checks the successful actions, one-gas-short cases, invalid
immediates, underflow, and jump destinations in and outside PUSH payloads.
[EIP-8024](https://eips.ethereum.org/EIPS/eip-8024)

The full 260-job Lean build completed. The serial transaction, world and
environment suite passed 79 tests. The separate inventory and symbolic
storage checks passed. Logs are in `target/tv-m4-split-build.log`,
`target/tv-m4-split-tests.log`, `target/tv-m4-operation-inventory.log`
and `target/tv-m4-split-symbolic.log`.

The compiler's opt-in `SOLAR_TV_WORLD` hook uses this checker for changed
MIR and EVM IR pairs. It passes through the actual fork and gas policy,
and retains the fixture fingerprint, explicit execution and state budgets,
and the two checked image fingerprints. The MIR route assumes compiler
lowering and requires assemblable entry images. Both compiler-pass
regressions verify with independent native replay and produce the same
compiler output as the corresponding ordinary run. See
`target/tv-m4-hook-focused.log`.

### Amsterdam transaction-block commitments

For decoded legacy, EIP-2930 and EIP-1559 blocks, Lean computes the state trie from the complete
finite committed account list. Each account binds its nonce, balance,
storage trie and bytecode hash. Lean also computes the type-2 receipt trie
and logs bloom from the executed receipts. Rust reconstructs them
independently from committed `evm2` accounts and Alloy's trie and receipt
encoders. The checker tests each supplied header field. A one-bit change in
the expected state root, receipt root or logs bloom fails that field check.
[EIP-2718 receipt envelopes](https://eips.ethereum.org/EIPS/eip-2718)

Legacy and access-list replay use their respective pinned transaction
handlers. Lean checks fixed gas price and chain admission, the prepaid
access-list tariff, slot warmth and the type of each receipt. The mixed
block has a legacy receipt followed by type 1. All four focused envelope
tests passed. See `target/tv-m4-envelopes-focused.log`.

The proof generator discovers the hash inputs by evaluation and proves
each Keccak equality in the kernel. A Lean theorem equates lookup of the
checked hashes with direct Keccak for every input. The final equality
checks the roots computed from the execution, the replay observations,
and the supplied header comparison.

For longer encodings and runtime images, the generator proposes one
Keccak state per rate block. The kernel checks each absorption and binds
the full sequence to the padded bytes and the resulting digest. This
uses the same Keccak model as the shorter direct hash checks.

The full 261-job Lean build completed and all 41 serial transaction tests
passed. The block receipt is in `target/tv-m4-block-commitments.json`. The
compiler SHA-256 is `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c`.
The replay SHA-256 is `f73967a658abb963b4d77539fcb03014fca2f0a538a22dd60a13c8e71f23caaf`.

### Amsterdam execution-layer withdrawals

The block checker applies supplied withdrawals after all transactions and
before computing the post-state root. Lean checks each Gwei-to-wei credit
and commits the ordered withdrawal list by its positions in the block.
Admission checks positive amounts and consecutive indices within the list.
The checked header may include the withdrawals root. The Rust trace
uses Alloy's withdrawal encoding and independently applies balance
credits to its committed accounts. [EIP-4895](https://eips.ethereum.org/EIPS/eip-4895)

The decoded fixture takes initial accounts, signers and consensus-layer
withdrawal information as inputs. The header-bound checks below also
authenticate the pre-state and support signed input bytes.

### Amsterdam blob envelopes

Lean checks the blob fee cap, versioned hashes, sender funds and the
separate blob fee charged at the supplied block price. The replay checks
the value returned by BLOBHASH, sender debit and beneficiary tip.
Block inclusion checks the blob budget alongside execution and state
gas. A block with 21 blobs passes, including type-3 receipt encoding,
and a block with 22 blobs fails admission. All three targeted tests
passed. See `target/tv-m4-blob-focused.log`. [Amsterdam gas specification](https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/vm/gas.py)

### Amsterdam set-code envelopes

The kernel verifies signed authorization recovery and accounts for the
intrinsic charge on each tuple. At runtime, the first applicable leaf
write and net-new designator pay their execution and state charges.
The transaction drops all authorizations if a runtime preparation debit
exhausts the budget. Once the message starts, its own checkpoint preserves
the applied authorizations through revert or halt.

The exact fixture reverts at 67,010 gas. At 67,006 gas the authorization
survives a message halt. At 67,005 gas the runtime authorization debit
halts before the message and restores the authority account. The new
authority case adds the 183,600 account reservation. Rust replay also
checks commitment of a reverted type-4 receipt. The focused tests
passed in `target/tv-m4-set-code-focused.log` and
`target/tv-m4-set-code-block.log`.

### Amsterdam parent-derived header checks

The `amsterdam_header` fixture supplies a previously validated BPO5 or
Amsterdam parent. Lean checks the parent hash over its RLP, block number,
timestamp, strict gas-limit adjustment bound, base fee, excess blob gas,
and post-Merge header constants. Rust computes the parent hash and fee
updates independently with Alloy. The kernel also checks the blob base fee
using the bounded Taylor series. The fixture verifies the Amsterdam
header extension's presence. Its execution commitments are checked in
the block model.
[Amsterdam header rules](https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/fork.py)

The regression admits a child with base fee 104 and excess blob gas
655,360 against its supplied BPO5 parent. It rejects mutations to the
parent hash, timestamp, gas limit, base fee and excess blob gas. The
264-job Lean build and serial focused test passed. See
`target/tv-m4-header-build.log` and `target/tv-m4-header-focused.log`.

### Amsterdam transaction blocks bound to headers

The block checker uses the same parent validation, then checks the supplied
starting accounts against the parent's state root. It takes the execution
environment from the child and uses the checked parent hash for the
immediately preceding `BLOCKHASH`. The fixture can supply earlier hashes
within the 256-block window as validated chain context. Omitted history
entries evaluate to zero. After execution, the checker compares split
block gas, blob gas, post-execution commitments and cumulative receipts.
Decoded transactions supply their outer signers. The flags and input form
select the additional header checks recorded in `header_checks`.

The regression returns the number, timestamp, beneficiary, randomness, gas
limit, base fee, blob fee, slot and three historical hashes from Amsterdam
bytecode. Lean checks these observations and the header-bound roots against
Rust. A changed pre-state balance or a history entry that attempts to
override the parent fails admission.

### Amsterdam signed block envelopes

The wire fixture supplies the exact block transaction bytes. Alloy
decodes the five supported EIP-2718 types and exports a field witness.
Lean reconstructs the canonical bytes and checks that they equal the
input. The kernel checks each secp256k1 recovery against Alloy and proves
that these authenticated envelopes are the ones the block executes.
The ordered trie uses the checked wire bytes as its values and compares
its root with both Alloy and the child header. Malformed or unsupported
wire formats fail at the decoder boundary.
[Typed transaction envelopes](https://eips.ethereum.org/EIPS/eip-2718)

The mixed block checks legacy, access-list, dynamic-fee, blob and set-code
signatures and receipts. Each receipt returns the recovered `ORIGIN`.
The sender nonce advances five times and the header gas is 91,119. The
block's state, receipt, withdrawals and transaction roots match the child
header. Changing one bit of the transaction root fails the header check.
A canonical wire envelope carrying a high-`s` signature fails admission.
The proof report is `target/tv-m4-wire-bound.log`.

### Amsterdam system calls and execution requests

For header-bound fixtures with `system_calls`, Lean runs the beacon-root
and parent-hash calls before the user transactions. After withdrawals,
it extracts the ABI-framed deposit logs and runs the withdrawal,
consolidation, builder deposit and builder exit request contracts. The
requests hash commits the nonempty outputs in type order. System calls
use a separate execution budget and state reservoir. They do not add
fees or receipts to the user transaction sequence. The post-state root
includes the committed system writes. Pinned `evm2` executes the system
messages and Alloy independently computes the requests hash.
[Amsterdam block execution](https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/fork.py), [EIP-7685](https://eips.ethereum.org/EIPS/eip-7685)

The fixture binds the beacon and history slot writes, detects the
withdrawal credit in the post-execution request, and commits one deposit
event and a builder request. It rejects a changed requests hash and a
malformed deposit payload. The supplied system bytecode is part of the
parent state commitment. The proof uses the execution-spec base-fee
context. The pinned system-call API uses zero for `GASPRICE`, and the
supplied system code does not observe it. See
`target/tv-m4-system-certificate.log` and `target/tv-m4-system-tests.log`.

### Amsterdam block access lists and complete body checks

The split-gas interpreter emits account and persistent slot accesses at
the corresponding pre-state gas checks. The trace survives state rollback
in child frames and during authorization failure. The block checker groups
reads and final state changes at index zero, each signed transaction index,
and the post-execution index. It sorts addresses and keys, preserves earlier
writes when a later write is a no-op, and checks the 2,000-gas item budget.
Lean builds the exact RLP and binds its Keccak hash to the child header.
Pinned `evm2` records the accesses independently and Alloy encodes its list.
The kernel compares the RLP bytes, item count, hash and admission result.
[EIP-7928](https://eips.ethereum.org/EIPS/eip-7928)

The complete body fixture enables signed wire transactions, system calls
and access-list checks together. Its 17 items include the reverted child's
slot reads and rolled-back write, and exclude the address whose access
failed the pre-state gas check. The certificate checks the request hash,
transactions, state, receipt and withdrawals roots, logs bloom, and header
gas and blob gas against the actual execution. The other regressions
exercise mutated roots, bloom, header fields and withdrawal ordering.
The item-budget test
rejects an empty-user-transaction block whose system calls exceed its
separate access-list allowance. See `target/tv-m4-bal-certificate.log`.

The admitted full-body scope is the mainnet Amsterdam execution context
with a supplied BPO5 or Amsterdam parent and a complete finite pre-state.
The parent is assumed previously validated. Older hashes, beacon data and
consensus-layer withdrawal eligibility come from the chain context.
The fixtures admit empty ommers and accept at most 16 envelopes, 16
withdrawals, and 32 starting accounts. The normalized JSON replay limit is
128 KiB, so canonical block encodings in this scope are smaller than the
protocol block-size cap. The checker budgets 512 instruction steps per user
transaction and 4,096 per system call. Unsupported envelopes, larger
fixtures, and executions beyond those bounds remain explicit. The scope
covers execution-layer effects and commitments for those fixtures.
[Amsterdam block execution](https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/fork.py)

The serial verification passed all 59 transaction regressions across
the suite and its two focused reruns, plus 44 world, environment and
schema checks. The Lean build completed 267 jobs. The reruns use a
360-second limit for the composed block and check decimal history keys
through the corrected decoder. See `target/tv-m4-verification.txt` for
the evidence paths and executable and fixture fingerprints.

### Symbolic stateful cuts and compiled Amsterdam block

`Stateful.lean` relates a funded decoded SSTORE to the increment of its live
storage word. The cut requires the decoded slot and increment on the stack,
the current journal's price, and the SSTORE sentry. The counter theorem
composes these effects for any iteration count and starting word. A query
at a different account, slot, or storage kind retains its initial value.
The nested counter theorem uses `Child.finish` to publish the carried
counter on success or read the caller's checkpoint on rollback. Account
and slot identities, the starting journal and the count are symbolic.

The MIR and Amsterdam bytecode copy theorems use the same pre-write byte
snapshot. The read-window result specifies which bytes come from that
snapshot, which stay unchanged, and which read as zero. The theorems admit
overlap in either direction and require the modeled memory expansions at
both cuts. The Amsterdam theorem checks the execution charge and preserves
the state-gas pools. The sibling refill theorem proves repayment and rollback
for symbolic execution balances, a symbolic inherited reservoir and a
state charge large enough to exhaust that reservoir.

`AmsterdamStateful.sol` supplies the fresh compiler capture. The first
child writes a new slot with a 97,920 state charge, using the 50,000-gas
reservoir and spilling 47,920 into execution gas. The second child clears
the same slot. Lean checks its negative ledger and the parent's restored
reservoir. If that child reverts, the first child's write and spill survive.
If the parent reverts, the root checkpoint restores all call and loop
writes and removes their logs. The bytecode cases include a high-bit
address operand, the same slot number in different accounts, both copy
directions, growth with overlap, and execution exhaustion.

The compiled block runs commit, child rollback, and root rollback in
order. The loop counter advances from 10 to 15. The child keeps the
value 42 from the second transaction, and a separate account retains 99
in the same slot. The transaction checker compares fees, nonce increments,
receipt gas, logs and the committed accounts. The decoded block also checks
the state, receipt and withdrawals roots, logs bloom, both block gas
components, and rejection one gas below the initial state admission limit.
Its execution and state totals are 143,097 and 97,920. The header records
143,097, and receipts cumulatively charge 231,429.
The outer signers and complete finite pre-state are supplied. The new
block uses decoded envelopes and the existing 512-step transaction bound.

The same driver recompiles the pinned Solady WETH archive for Amsterdam
and compares ABI and bytecode with capture enabled and disabled. Its
block deposits seven wei through `receive`, withdraws seven wei through
the emitted value-bearing CALL, and then attempts a second withdrawal.
The deposit creates two storage cells. The withdrawal clears them and
returns the ether. The third receipt reverts and still pays fees. The
successful mint and burn each have one token Transfer log and one
Amsterdam ether transfer log. The final WETH balance and storage are
empty. The 195,840 state-gas total determines the header gas. The
execution total is 115,798, and the cumulative receipt charge is 301,471.

The symbolic theorems certify the individual cuts and their stated
compositions. The compiled block certificate executes concrete calldata
and accounts through settlement. Automatic discovery and an all-input
correspondence proof for the entire parent and its children remain open.

Lean 4.34.1 checked the symbolic laws and the concrete certificates. The
reported laws use `propext`, `Classical.choice` and `Quot.sound`. The
compiler and Rust 1.100 replay use the pinned corpus executables. Both
captures preserve ABI and creation and runtime bytecode.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `ce872f0809c59fa08554e8b2b97c1f3897c1ba0b481a67c9df8c5f47edb06f48` |
| Rust replay | `e6c90a2f73d91585e9a384b96cbf618f4f875b34f408929bfb95ed792c143973` |
| Amsterdam WETH compiler input | `d8ceb9b0092170fd24a55a7761080850d83cbade5e24285e15719ca6acfb65c6` |
| Amsterdam WETH runtime | `e345d0b35e2214a77e287b1505dcfd3b03443210874904a452bf0339c1681ad5` |
| `target/tv-m4-stateful.xH8iQl/verified-final/report.json` | `80605b2a6d8561c3ccf54a20289e4b3852c9308f7f35312cdb82f3cd31f526b7` |

### Full corpus after MIR and backend coverage

The serial audit at `01b6201301` used `evaluate --all --timeout 3 --seed 0`.
Every capture ID, pinned source and emitted output matches the preceding
complete audit. Each contract also emits identical ABI, creation bytecode
and runtime bytecode in the baseline and capture compilations. The proof
budget is three seconds per checker call. Larger targeted gates keep their
own counts and budgets.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `7d123ab7483266256ead8e4b3d86cbce427376f186b5714969110d19139335e8` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Pinned Rust replay | `649ae6a1ae51d75ca501093d1a0f0a1181ff098d4f386e09b6e5754c01374365` |
| Lean checker on 4.34.1 | `c1e21b1c3873121dc3adf07e9502900196744fe7c52370de649719d8955437e5` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Complete results.json | `5f8488b21551ea6732b476a30c1c0e99640099eb1228398a43b0f9f64d7fe8a5` |

| Contract | Input SHA-256 | ABI and bytecode output SHA-256 |
| --- | --- | --- |
| Solady WETH | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `5e5fb3a0613c6ec21d8b61be398fc1ee325fcce75b144d13107356276d288213` |
| Morpho Blue | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `8ef2219d25d2b256dad76949a880ba655074bee6eb7f53bdf38e14381f43d8a0` |

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 242 | 60 | 28 | 0 |
| OpenZeppelin ERC20Mock | 372 | 266 | 47 | 59 | 0 |
| Morpho Blue | 1,526 | 884 | 462 | 180 | 0 |
| Total | 2,228 | 1,392 | 569 | 267 | 0 |

| Layer and pass | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| evmir `block-cse` | 10 | 4 | 5 | 1 | 0 |
| evmir `block-layout` | 368 | 299 | 68 | 1 | 0 |
| evmir `cfg-simplify` | 7 | 5 | 2 | 0 | 0 |
| evmir `cfg-simplify-early` | 291 | 130 | 151 | 10 | 0 |
| evmir `compact-pushes` | 118 | 73 | 44 | 1 | 0 |
| evmir `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| evmir `dce` | 2 | 0 | 0 | 2 | 0 |
| evmir `inline-returns` | 14 | 7 | 6 | 1 | 0 |
| evmir `late-word` | 19 | 0 | 18 | 1 | 0 |
| evmir `loop-layout` | 29 | 27 | 2 | 0 | 0 |
| evmir `outline` | 7 | 1 | 6 | 0 | 0 |
| evmir `peephole-early` | 35 | 11 | 24 | 0 | 0 |
| evmir `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| evmir `reorder-pushes` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-normalize` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-reschedule` | 17 | 0 | 17 | 0 | 0 |
| evmir `tail-merge` | 49 | 45 | 3 | 1 | 0 |
| evmir `terminal-dedup` | 124 | 106 | 18 | 0 | 0 |
| mir `byte-run-loads` | 14 | 14 | 0 | 0 | 0 |
| mir `call-cleanup` | 1 | 0 | 0 | 1 | 0 |
| mir `cfg-simplify` | 144 | 120 | 0 | 24 | 0 |
| mir `check-elim` | 7 | 2 | 4 | 1 | 0 |
| mir `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| mir `cse` | 48 | 37 | 3 | 8 | 0 |
| mir `dce` | 86 | 66 | 0 | 20 | 0 |
| mir `dead-arg-elim` | 11 | 0 | 11 | 0 | 0 |
| mir `egraph` | 116 | 90 | 0 | 26 | 0 |
| mir `evm-inst-schedule` | 32 | 0 | 14 | 18 | 0 |
| mir `function-dce` | 3 | 0 | 0 | 3 | 0 |
| mir `indvar-simplify` | 2 | 0 | 2 | 0 | 0 |
| mir `inline` | 58 | 2 | 51 | 5 | 0 |
| mir `integer-cleanup` | 35 | 0 | 19 | 16 | 0 |
| mir `jump-threading` | 52 | 42 | 6 | 4 | 0 |
| mir `licm` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-abi` | 65 | 57 | 2 | 6 | 0 |
| mir `lower-abi-encode` | 16 | 15 | 0 | 1 | 0 |
| mir `lower-alloc` | 19 | 11 | 7 | 1 | 0 |
| mir `lower-arithmetic` | 16 | 9 | 7 | 0 | 0 |
| mir `lower-builtins` | 6 | 5 | 1 | 0 | 0 |
| mir `lower-checks` | 31 | 31 | 0 | 0 | 0 |
| mir `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| mir `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| mir `lower-immutables` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-integers` | 55 | 54 | 1 | 0 | 0 |
| mir `lower-mapping-slots` | 32 | 22 | 10 | 0 | 0 |
| mir `lower-memory-objects` | 27 | 26 | 1 | 0 | 0 |
| mir `lower-memory-zero` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-slices` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| mir `memory-dse` | 10 | 3 | 6 | 1 | 0 |
| mir `memory-dse-unread` | 1 | 1 | 0 | 0 | 0 |
| mir `merge-aborts` | 42 | 7 | 20 | 15 | 0 |
| mir `place-reads` | 33 | 29 | 0 | 4 | 0 |
| mir `sccp` | 12 | 9 | 2 | 1 | 0 |
| mir `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| mir `specialize` | 1 | 0 | 0 | 1 | 0 |
| mir `spell-width-tests` | 38 | 1 | 20 | 17 | 0 |
| mir `storage-dse` | 10 | 10 | 0 | 0 | 0 |
| mir `storage-promotion` | 12 | 12 | 0 | 0 | 0 |
| mir `word-sequence` | 6 | 1 | 4 | 1 | 0 |
| mir `word-sequence-early` | 1 | 0 | 1 | 0 | 0 |

The verified count moved from 1,059 to 1,392 under the same budget.
A timeout or unsupported result leaves
the corresponding check open under this budget. Failed checks include
0 tool errors, 0 inconclusive results and
0 independently confirmed counterexamples.

Matching saved targeted reports to the same capture IDs identified MIR
inlining as the largest outstanding group at this baseline. It verified two of 58
`inline` captures, with 51 unsupported and five timeouts. The checker
rejected 36 after inlining changed a retained body and removed a call
target. Another 12 reached a function-local route that excludes GAS.
A rooted module certificate needs to retain both the changed entry
closures and their ordered effects.

### Strict MIR inlining audit

The serial `evaluate --all --require-verified --pass inline --timeout 120
--seed 0` run verifies all 58 pinned captures. Every capture ID and input
and output fingerprint matches the full audit. Normal and capture
compilation agree on ABI, creation bytecode and runtime bytecode.

| Contract | Verified | Changed entry proofs | Certificate SHA-256 |
| --- | ---: | ---: | --- |
| Solady WETH | 16/16 | 8 | `04f92117faa8b23214e5d9bf84e751b40febdcda16963483dee69f16029627e6` |
| OpenZeppelin ERC20Mock | 13/13 | 5 | `91667bab756b4982e03d10b009489f7060676c5f29bc3a748d18d74728db11a1` |
| Morpho Blue | 29/29 | 10 | `8426cff9af58e362c66dc5bff34f0e04c02bc35a47229f0e10c55634b4bbf7aa` |

The compiler executable fingerprint is
`f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c`.
The serial launcher and replay fingerprints match the full audit above.
The Lean checker fingerprint is
`57bb55b11c5853e4af58e9e4d75d8a51ebfdd39831223db836e6710a38260930`.
The complete `target/tv-inline-final/results.json` has SHA-256
`a734499fe221b568aadc8789dc5f2a5d4b6197fa7a77ea3481cbbe2a2a720c2b`.

Lean checks the public entry table and the closed set of unchanged
callees. It compares the expanded typed effect trees of changed entries
for every logical argument, environment, initial state and shared effect
handler. Calls to unchanged function closures keep a named request.
The kernel checks initialization of admitted two-word products.
Checks, messages, returndata and GAS keep their operands and order.
The typed renderer and bindings from these requests to their concrete
handlers are trusted. Physical gas and backend placement remain open.

The live hook emits a module certificate for a Solidity storage-reading
helper. Normal and validation-enabled compiles produce identical ABI,
creation bytecode and runtime bytecode, with contract output SHA-256
`99df4a4cd52613c63c437e1b40c55780477d1ad64c4ba197ef67fdc8c7ae7fd1`.

Independent Rust replay gives the same maximum allowance on the
original and inlined WETH pair for the Permit2 path. Changing the
inlined flag gives zero and loses the module certificate. The replay
under `target/tv-routed-heap/inline-weth-native.json` has SHA-256
`2e037a498ad0103ab99a6eae3ceebefd01c6d6a2ceb3483ccf06af603203589d`.

### Strict MIR width-test audit

The serial `evaluate --all --require-verified --pass spell-width-tests
--timeout 120 --seed 0` run verifies all 38 pinned captures. Each capture ID
and raw before and after hash matches the complete audit above. All three
standard JSON inputs and contract outputs have the same hashes. Normal and
capture compilations agree byte for byte on ABI, creation bytecode and
runtime bytecode.

| Contract | Selected | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 7 | 7 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 8 | 8 | 0 | 0 | 0 |
| Morpho Blue | 23 | 23 | 0 | 0 | 0 |
| Total | 38 | 38 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Pinned Rust replay | `6f076080b27434487fc9ef6a1bc8275fbfee1c608198e949b4dd83b42e42d6b8` |
| Lean checker on 4.34.1 | `6ab540a83282f9745e7c65d2144e91ed9572359acb96a8732c54ac86f98e8a2d` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| `target/tv-width-final/results.json` | `b9fd5af3bb608d7b6f26190e76470d73457ff1ef15d4f034020dd0da657ab809` |

The selector proposes same-block guard expressions over defined typed
operands. Lean proves the branch equations for arbitrary leaf values and
arbitrary successor outcomes, including exchanged branch destinations.
The kernel also checks correspondence of the projected CFGs, live
locals, phi writes and the direct callee closure. The compiler structural
export and attachment of pure expressions to their imported operands are
trusted. Effects use the unpriced MIR model with shared handlers. ABI
initialization, backend placement and physical gas are separate obligations.

The live hook validates the captured WETH `transferFrom` function and
preserves its compiler output. Increasing one shift from 160 to 161
loses the CFG proof. Lean and the independent Rust interpreter agree on
the counterexample with calldata bit 160 set.

### Full corpus after the Morpho IRM proofs

The serial audit at `3389c53fcd` used `evaluate --all --timeout 3 --seed 0`.
Every capture ID binds the same capture record and before and after IR
hashes as the preceding full audit. The three pinned input hashes match,
and baseline and capture compilation produce identical ABI, creation
bytecode and runtime bytecode. The checker fingerprint stays constant
throughout the run. The proof budget is three seconds per checker call.
This run serializes Solar TV checks. Separate Foundry builds overlapped
part of the audit, so timeout counts reflect the observed wall-clock load.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Pinned Rust replay | `afd4d44b1a2d91c975b6bca3dc1fb6531bf48d8d3750bf4c114ec6071afa1c7a` |
| Lean checker on 4.34.1 | `16898edceb41719ca93d1f8db65e95abeb2ddf96a519a429d0ae67e2be79d2a6` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Complete results.json | `8c777978fff2fb2f69c82e8fb26389ea9640eac01c5a728d4eb7cb011c32bd5a` |

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | :---: | :---: | :---: | :---: | :---: |
| Solady WETH | 330 | 250 | 38 | 42 | 0 |
| OpenZeppelin ERC20Mock | 372 | 282 | 36 | 54 | 0 |
| Morpho Blue | 1526 | 866 | 436 | 224 | 0 |
| Total | 2228 | 1398 | 510 | 320 | 0 |

| Contract | Input SHA-256 | ABI and bytecode output SHA-256 |
| --- | --- | --- |
| Solady WETH | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `5e5fb3a0613c6ec21d8b61be398fc1ee325fcce75b144d13107356276d288213` |
| Morpho Blue | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `8ef2219d25d2b256dad76949a880ba655074bee6eb7f53bdf38e14381f43d8a0` |

| Layer and pass | Captured | Verified | Unsupported | Timed out | Failed |
| --- | :---: | :---: | :---: | :---: | :---: |
| evmir `block-cse` | 10 | 3 | 5 | 2 | 0 |
| evmir `block-layout` | 368 | 296 | 68 | 4 | 0 |
| evmir `cfg-simplify` | 7 | 4 | 2 | 1 | 0 |
| evmir `cfg-simplify-early` | 291 | 123 | 151 | 17 | 0 |
| evmir `compact-pushes` | 118 | 71 | 44 | 3 | 0 |
| evmir `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| evmir `dce` | 2 | 0 | 0 | 2 | 0 |
| evmir `inline-returns` | 14 | 7 | 6 | 1 | 0 |
| evmir `late-word` | 19 | 0 | 18 | 1 | 0 |
| evmir `loop-layout` | 29 | 27 | 2 | 0 | 0 |
| evmir `outline` | 7 | 1 | 6 | 0 | 0 |
| evmir `peephole-early` | 35 | 11 | 24 | 0 | 0 |
| evmir `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| evmir `reorder-pushes` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-normalize` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-reschedule` | 17 | 0 | 17 | 0 | 0 |
| evmir `tail-merge` | 49 | 44 | 3 | 2 | 0 |
| evmir `terminal-dedup` | 124 | 106 | 17 | 1 | 0 |
| mir `byte-run-loads` | 14 | 12 | 0 | 2 | 0 |
| mir `call-cleanup` | 1 | 0 | 0 | 1 | 0 |
| mir `cfg-simplify` | 144 | 116 | 0 | 28 | 0 |
| mir `check-elim` | 7 | 2 | 3 | 2 | 0 |
| mir `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| mir `cse` | 48 | 35 | 2 | 11 | 0 |
| mir `dce` | 86 | 62 | 0 | 24 | 0 |
| mir `dead-arg-elim` | 11 | 0 | 11 | 0 | 0 |
| mir `egraph` | 116 | 83 | 0 | 33 | 0 |
| mir `evm-inst-schedule` | 32 | 0 | 14 | 18 | 0 |
| mir `function-dce` | 3 | 0 | 0 | 3 | 0 |
| mir `indvar-simplify` | 2 | 0 | 2 | 0 | 0 |
| mir `inline` | 58 | 29 | 11 | 18 | 0 |
| mir `integer-cleanup` | 35 | 0 | 18 | 17 | 0 |
| mir `jump-threading` | 52 | 41 | 6 | 5 | 0 |
| mir `licm` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-abi` | 65 | 54 | 2 | 9 | 0 |
| mir `lower-abi-encode` | 16 | 14 | 0 | 2 | 0 |
| mir `lower-alloc` | 19 | 9 | 9 | 1 | 0 |
| mir `lower-arithmetic` | 16 | 9 | 7 | 0 | 0 |
| mir `lower-builtins` | 6 | 4 | 1 | 1 | 0 |
| mir `lower-checks` | 31 | 31 | 0 | 0 | 0 |
| mir `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| mir `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| mir `lower-immutables` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-integers` | 55 | 50 | 5 | 0 | 0 |
| mir `lower-mapping-slots` | 32 | 22 | 10 | 0 | 0 |
| mir `lower-memory-objects` | 27 | 24 | 3 | 0 | 0 |
| mir `lower-memory-zero` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-slices` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| mir `memory-dse` | 10 | 3 | 6 | 1 | 0 |
| mir `memory-dse-unread` | 1 | 1 | 0 | 0 | 0 |
| mir `merge-aborts` | 42 | 7 | 17 | 18 | 0 |
| mir `place-reads` | 33 | 29 | 0 | 4 | 0 |
| mir `sccp` | 12 | 9 | 2 | 1 | 0 |
| mir `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| mir `specialize` | 1 | 0 | 0 | 1 | 0 |
| mir `spell-width-tests` | 38 | 30 | 0 | 8 | 0 |
| mir `storage-dse` | 10 | 9 | 0 | 1 | 0 |
| mir `storage-promotion` | 12 | 11 | 0 | 1 | 0 |
| mir `word-sequence` | 6 | 1 | 4 | 1 | 0 |
| mir `word-sequence-early` | 1 | 0 | 1 | 0 | 0 |

The report records zero tool errors, inconclusive checks and confirmed
counterexamples. The three-second count increased from 1,392 to 1,398.
The separate strict gates for early CFG simplification, ABI lowering,
ABI encoding, dispatch lowering, inlining and width tests have larger
budgets and retain their own completion counts. Among passes without a
complete strict gate, EVM IR `block-layout` accounts for the largest gap
in this run, with 68 unsupported captures and four timeouts. The next
coverage work starts with the unsupported layout captures, followed by
`compact-pushes` with 44 unsupported captures and three timeouts.

### Physical entry audit for block layout

The three-second census verified 296 of the 368 pinned `block-layout`
captures. Serial `--entry-trace` retries with 120 seconds per Lean stage
verify all 72 remaining regions using eight shared Cancun entry
certificates. The join checks each capture ID, both unchanged raw IR
hashes, and presence of the region's label in both checked source graphs.
The retries use the full audit's compiler and input fingerprints. The
three-second audit totals above are unchanged.

| Contract | Audit verified | Entry retries verified | Total verified |
| --- | ---: | ---: | ---: |
| Solady WETH | 38 | 7 | 45 |
| OpenZeppelin ERC20Mock | 54 | 13 | 67 |
| Morpho Blue | 204 | 52 | 256 |
| Total | 296 | 72 | 368 |

| Entry report | Regions covered by retry | Report SHA-256 |
| --- | ---: | --- |
| Morpho Blue `evmirfxoh4h` | 41 | `ad814900d8082514404d7babc81ee14c3f784634d59a566310aa69c7a2cca521` |
| Morpho Blue `evmirh5tcbX` | 7 | `ed65bd83de16d5435da3a79eeaf3ce908a82fb49fbc25876c2f6b5cda44b0105` |
| Morpho Blue `evmiro1cvnk` | 3 | `d65ba759ac03fd39b0cc0a55285590884ac56a66a73fc7695c10fb44173b28d6` |
| Morpho Blue `evmirvXF9vc` | 1 | `1207215ae9af5649cc8a4f14a7d2568d76cbb4f2134ca650dd40f468bd3313d6` |
| OpenZeppelin ERC20Mock `evmirabCHCf` | 10 | `857e8d84e3188c72f0816d06074ed0990a39b2a53ff2422d8b4e6f84ba7bfd98` |
| OpenZeppelin ERC20Mock `evmireFTNzQ` | 3 | `7828cf52b9d8edfeb3de228e5bc99454a743e65c9f8359527218408283eee6da` |
| Solady WETH `evmirb379iv` | 6 | `f8d6b2c5c338a17b6284d60e5d443c99ccd435ba7256cff92005a767c2367c7e` |
| Solady WETH `evmirYYabnt` | 1 | `9af8ada4b7f2a44b306e878b82ae23d59fd6f64150e76b8e5a1b32daacd7ef69` |

The largest Morpho pair contains 41 of the 72 retries. Its raw IR hashes
and the Lean checker fingerprint shared by every retry are recorded below.

| Artifact | SHA-256 |
| --- | --- |
| Before IR | `dae865fd353b0be4cf42183bae7f46f46509db76663fe4bcf820c4d3c906e497` |
| After IR | `53cf91f5c40c5d9badb9a12703caadea1b2f324ab42bae4ac633bf09d50245ed` |
| Lean checker on 4.34.1 | `b45fb5cfada28383dfdbda218e0bc7dead5f8c8fc2ce65a1d7cd298f2972a8b6` |

The kernel checks physical EVM IR entry with an empty stack. For the
largest pair it checks 15,954 logical actions, 178 resolved stack-carried
returns and reachable stack bounds for 101 changed transfers on each
side. ERC20Mock uses the unpriced structural policy. Morpho and WETH
use shared position-independent interaction handlers and preserve
interaction requests under shared preceding replies. Immutable slots
are shared. Physical gas, forwarded gas and child behavior remain
environment obligations. The Rust export supplies the source graph for
the kernel correspondence check. These certificates use IR semantics
and the compiler's opcode schema. The emitted bytes and concrete EVM
replay are outside the retry proofs.

### Physical entry audit for compact PUSHes

The full audit above verified 71 of the 118 pinned `compact-pushes`
captures. Five serial `--entry-trace` retries with 120 seconds per Lean
stage cover all 47 remaining regions. The join checks the capture IDs,
unchanged before and after IR hashes, and the covered labels on both
sides. The compiler and source fingerprints are those of the full audit.

| Contract | Audit verified | Entry retries verified | Total verified |
| --- | ---: | ---: | ---: |
| Solady WETH | 2 | 3 | 5 |
| OpenZeppelin ERC20Mock | 2 | 4 | 6 |
| Morpho Blue | 67 | 40 | 107 |
| Total | 71 | 47 | 118 |

| Entry report | Regions covered by retry | Report SHA-256 |
| --- | ---: | --- |
| Morpho Blue `evmirO0R3PD` | 39 | `8b67d54d119d5a5fad505b8f0be31d2d70f8d55061fed473429deeacde47775a` |
| Morpho Blue `evmirfiWjak` | 1 | `f6d00b0c402924fe0e6a80ff0fcd8a7cab826eab172c8b2af8c0e41117e7b6ce` |
| OpenZeppelin ERC20Mock `evmir7uHTUu` | 1 | `3428d9a2cff4032d895d2953714914941955975b1a2e98a56e160661a5ad9c6d` |
| OpenZeppelin ERC20Mock `evmirEseLY6` | 3 | `d389a667eebf1aff1aaee0d4c199ac671de8a15f501a6643526ad54ba5af67f5` |
| Solady WETH `evmir5Vv94e` | 3 | `0db5ac46306e393d17ba54b498dfa41b6573464863fbfe593f1bfeb98b511aef` |

The largest Morpho pair timed out at 120 seconds in the original
single-file certificate. The new certificate checks continuation
provenance, recipe rows, address-fold facts and stack bounds in bounded
batches. Lean checks that literal offsets start at zero and advance by
exactly the verified outputs of each row, and that the assembled graph
and recipe charges agree with the proposed result. The proof covers
288 labels, 261 recipes, 12 address folds and 178 resolved returns on
each side. Its after IR is the before IR of the largest layout pair.

| Artifact | SHA-256 |
| --- | --- |
| Before IR | `6af690dc2e99104cdde412147293fd84eaf280c2077fba9b560ee6a5657e54f5` |
| After IR | `dae865fd353b0be4cf42183bae7f46f46509db76663fe4bcf820c4d3c906e497` |
| Lean checker on 4.34.1 | `56cc7a3e395841fc2b83a277e0037f3d6891d70338b5bd2f11976c24b9870d9a` |

The kernel checks the Cancun recipe tariffs and equality of literal
outputs under sufficient funding. For Morpho and WETH calls with
interactions, matching requests use shared preceding replies and
position-independent handlers. Actual `GAS` and code-size replies,
physical transfer charges, forwarded gas and child behavior remain
environment obligations. The Rust exporter supplies the source graph.
The corpus retries prove IR correspondences. Independent replay tests
exercise a wrong literal and a wrong folded address, and confirm the
observed divergence against the Lean execution model.

### Guarded MIR integer cleanup

The serial `evaluate --all --pass integer-cleanup --timeout 15 --seed 0`
run verifies 21 of 35 captures. The same budget on the preceding checker
verified zero, with 29 unsupported, five timeouts and one inconclusive
check. The new run has zero timeouts, failed checks or counterexamples.
All 35 capture IDs and pinned inputs match the preceding run. The ABI,
creation bytecode and runtime bytecode match between plain and capture
compilation for each contract.

| Contract | Verified | Unsupported |
| --- | ---: | ---: |
| Solady WETH | 5 | 2 |
| OpenZeppelin ERC20Mock | 6 | 1 |
| Morpho Blue | 10 | 11 |
| Total | 21 | 14 |

| Artifact | SHA-256 |
| --- | --- |
| Compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Pinned Rust replay | `e829627c74937c09a8d331602150c67b642f96a359bb2116110e507093b1a9df` |
| Lean checker on 4.34.1 | `858d64b20c1f96cf7b0f7381b50fb5ea8a52f88780518d4da389ff2af2e974b1` |
| Complete results.json | `464c687b19f91a7add9f582b55e6cfc3ec75c887e89c1bf7c346dddd96c20fb4` |

Lean uses the condition on the reached branch to prove that a low mask
leaves its input unchanged. WETH `balanceOf`, for example, checks that
the decoded calldata word fits in 160 bits before using it in the
storage-key calculation. The resulting effect tree has identical
requests and terminal outcomes for arbitrary replies and handlers.
The compiler parser, independent source export and effect-tree renderer
remain trusted. A regression widens an eight-bit guard by one and checks
that the mask removal loses its proof. The pinned Rust replay agrees
with Lean on the different returned words when calldata is 256.
This run leaves two `transferFrom` proofs and 12 captures containing
`GAS` in a body or supplied callee.

A second serial run at the same budget verifies **23 of 35**. The
compiler, replay, pinned inputs, capture IDs, raw IR hashes and output
hashes match the 21-capture run. All 12 remaining captures require a
gas-observation proof. There are zero timeouts, failures or confirmed
counterexamples.

| Contract | Verified | Unsupported |
| --- | ---: | ---: |
| Solady WETH | 6 | 1 |
| OpenZeppelin ERC20Mock | 7 | 0 |
| Morpho Blue | 10 | 11 |
| Total | 23 | 12 |

| Artifact | SHA-256 |
| --- | --- |
| Lean checker on 4.34.1 | `9193d40ac15f7649936537beae01d0bf43302e7b45ce1bcf7ee351bbd527c397` |
| Complete results.json | `9d84d48e156de5305a985ca87ddc95af9bda6d70f4d6184da8c3893df82fb693` |

The two `transferFrom` trees exceeded the simplifier step budget. The
checker now proposes a prefix through the calldata reads and rejecting
branches. Lean checks request equality and both branches, then turns the
reached width conditions into unconditional mask equalities for the
remaining tree. The pinned WETH and ERC20Mock checks finish in 4.11 and
1.29 seconds, respectively. This is a compositional effect proof using
the same source-export and renderer boundary as the preceding run.

#### Shared interactions for the GAS-dependent captures

The opt-in `--function NAME --interaction-trace` mode checks the 12
unsupported pairs from the default audit with a shared heap floor and
arbitrary typed arguments. The certificate preserves ordered requests
and exits under shared replies, including the `GAS` request and the gas
operand passed to each call. The physical `GAS` value, call admission,
forwarded gas and child behavior remain separate obligations.

At 15 seconds per check, Lean verifies WETH `permit` and Morpho Blue
`flashLoan`. Eight other pairs are unsupported, including six whose
expanded call trees exceed the nesting bound. `_accrueInterest` and
`setFee` time out. The retry reports bind the unchanged raw IR hashes
to the original check IDs. A synthetic regression changes the operand
of `STATICCALL` by one and confirms that the conditional proof fails.
The ordinary serial gate retains the same 23 verified and 12 unsupported
results on identical inputs and bytecode.

| Artifact | SHA-256 |
| --- | --- |
| Lean checker on 4.34.1 | `4a3b571570270df095956499a4250f369a569c9f1ae0444125fc80b55753a752` |
| Shared-interaction retry results | `702c6b10364caa43f033078de30cb9c63331292ec716206e642bd59d92ca9331` |
| WETH `permit` entry report | `b68901580b4d8a99662d7eadafcf689b84164087730f7646a08bcd70629740c8` |
| Morpho `flashLoan` entry report | `238618b47b2dd373bc91d40dd955ae14cff9243b4a676e92f46774d431c56840` |
| Default results.json | `566c342bdde37566336b1ccb34cd9e4ec5bedc8471068cac328bf2578ebc6eb1` |

When inlining for this certificate fails, the checker retries with the
same typed bodies for closed sets of internal callees. Lean proves their
resolved function tables equal. The caller proof retains their function IDs,
arguments and result bindings as requests to the shared handler. This allows
a cyclic helper to be retained without granting an equivalence assumption
for a changed helper. A regression checks a loop with storage writes and
rejects a changed store value in its callee body.

The 15-second retained-callee retry reaches Lean for five Morpho entries
that previously exceeded the nesting bound. Their equality goals still
exceed the simplifier's budget. The retry preserves the status of all 12
checks. Its report at `target/tv-integer-cleanup-interactions-cuts/results.json`
has SHA-256 `1fd5b0f707606890c51977fe3ecc6da6eaa771bbebfe5644be4a1e6826eb567e`.

The path-local checker proves effect requests and guards one at a time.
Lean checks equal request operands before opening continuations with the
same reply. Branch congruence gives each continuation its own guard fact.
This lets the checker remove a low mask or boolean normalization even when
memory operations occur between validation and consumption. A regression
widens the admissible boolean word to include `2` and loses the proof.

At 15 seconds, the same 12 interaction checks now have three verified,
three unsupported and six timed out. The added proof is Morpho Blue
`setAuthorizationWithSig` for arbitrary typed inputs and shared replies.
The serial default audit still verifies 23 of 35, with 12 unsupported and
zero timeouts or failures. All 35 check IDs and raw capture hashes and the
three pinned input and output hashes match the preceding default run.
ABI, creation bytecode and runtime bytecode match between capture and plain
compilation on all three contracts.

| Artifact | SHA-256 |
| --- | --- |
| Lean checker on 4.34.1 | `f0296ae9ec37500fe0fdf02ace855911e4c494b65964229923f13cf5a5c9f944` |
| Path-local interaction results | `62cb51993379bf9c7f00a47a1ef7097ac84f6726ee8db79fee8f52969b924d8f` |
| Morpho `setAuthorizationWithSig` report | `c9bacba9789368c93ee4ec459c1f4b7062fcff9216675f4071a7507ea63e7802` |
| Default results | `81667b68181d2505f248229c4ca2127e692a6f3f3d61ebd4c08b233c6cc97444` |

#### Physical gas witnesses for integer cleanup

Replay the canonical MIR suffix after `integer-cleanup` on both snapshots
at `-Ogas` for Cancun, then emit creation and runtime bytecode. Both after
images match the pinned Solidity compilation byte for byte. The before
images use the same suffix starting from the capture before the pass.
The runtime sizes are 1,778 to 1,710 bytes for WETH and 8,618 to 8,463 bytes
for Morpho.

Lean checks the path from runtime PC 0 to each first call at 500,000
gas. It binds the opcode, recipient, gas remaining at the cut and the
stack operand requesting gas. The pinned Rust EVM independently replayed
both images and reported the same observations.

| Function | Before call PC | After call PC | Before requested gas | After requested gas |
| --- | ---: | ---: | ---: | ---: |
| WETH `permit` | 1543 | 1474 | 496,893 | 496,925 |
| Morpho `flashLoan` | 3662 | 3599 | 495,074 | 495,088 |

Lean also checks complete runtime execution of both images at the gas
budgets below. The pinned Rust replay independently agrees on the
outcome, return bytes, remaining gas and log count. The proof fixtures
use concrete calldata and accounts, a WETH signature that fails
verification, and a Morpho token stub that returns true with an empty
borrower callback. Fuel is bounded at 512 root steps for the Lean traces.

| Function | Root gas | Before | After |
| --- | ---: | --- | --- |
| WETH `permit` | 6,226 | Out of gas | Revert with `0xddafbaef` |
| Morpho `flashLoan` | 6,279 | Out of gas | Success with one log |

Both fixtures fail the `.exact` observation predicate and satisfy
`.refine`, whose policy allows improvement over an original out-of-gas
result. The two joined theorems use `propext` and `Quot.sound`. General
gas refinement and the connection from MIR proofs to emitted behavior
for arbitrary inputs remain open.

`target/tv-integer-cleanup-bytecode-probe/sha256.txt` fingerprints the
203 saved inputs, compiler and replay executables, emitted outputs,
Rust observations and Lean proof sources. Run `shasum -a 256 -c
tv-integer-cleanup-bytecode-probe/sha256.txt` from `target` to check them.

| Artifact | SHA-256 |
| --- | --- |
| WETH before runtime | `d3e6b1c2ca553bfacf5e459da28f82dc32d7f3a6047b6b5c8e7e1a12d298234a` |
| WETH after runtime | `1ee74796a6dd3aedbd6dcaeed93349b3ef0f0719d70a6a0d558519d7594fb438` |
| Morpho before runtime | `8c8fe4d87b1ea40bbc163b814a2e1886ebd4fb4b8575aed1979ea33a40240356` |
| Morpho after runtime | `d2c1c3d7bb22df8c2e0e9853f10f2657af1c547028e7287b0452a9943a23cd2e` |
| Evidence manifest | `e174d1a66b8866b77ce39d004588109886b446b349944b1c6bed2be7caf4688a` |

#### Gas refinement with an explicit root call schedule

The pinned compiler emits both `integer-cleanup` snapshots again from
the frozen capture hashes. For WETH and Morpho, the after creation and
runtime bytes match the original compilation. Lean checks a schedule of
exact call kind, destination, value, input bytes and resolved child code.
The schedule admits a prefix at exhaustion and requires every planned
call at the funded exit. Delegation, unexpected calls and creation are
excluded. The ordinary EVM computes admission, EIP-150 forwarding,
child effects, returned gas and rollback for each admitted call.

The WETH fixture supplies a zero `r` signature and permits a single
zero-value `STATICCALL` to Cancun `ECRECOVER`. The FlashLoan fixture
admits three zero-value calls in order, to a token returning true, a
borrower executing `STOP`, then the same token for repayment. The rule
matches the full calldata at each call. These worlds, calldata and two
initial budgets per contract define the scope of the certificate.

| Function | Initial gas | Before | After |
| --- | ---: | --- | --- |
| WETH `permit` | 6,226 | Out of gas | Revert `0xddafbaef` |
| WETH `permit` | 500,000 | Same revert, 493,742 gas left | Same revert, 493,774 gas left |
| Morpho `flashLoan` | 6,279 | Out of gas | Success with one log |
| Morpho `flashLoan` | 500,000 | Success, 493,707 gas left | Same success and log, 493,721 gas left |

The kernel proves `.refine` for all four pairs of executions from PC zero. On
funded runs it compares terminal status, returndata, committed accounts,
logs, refund and the inequality on remaining gas. Independent Rust
replay reproduces every observation and the ordered call inputs. The
refinement theorems use `propext` and `Quot.sound`. The certificate covers
these suffix-emitted images and selected worlds. General ABI inputs,
initial budgets and gas-sensitive child code remain open.

The reusable `CallRefinement` lemmas cover arbitrary paid child budgets.
For a prepared zero-value Cancun call with stable child effects and a
fixed debit, the parent pays that debit independently of how EIP-150
split the balance left after access and memory charges. The `ECRECOVER`
boundary instantiates this law with a 3,000-gas debit and the actual
recovery result. The two FlashLoan child programs have checked debits
of 16 and zero. Rust replay
of the token code reports out of gas at 15 and the expected return word
and residual gas at 16, 17 and 500,000. This checks the child boundary.
Deriving the complete parent budget and path invariant symbolically
remains open.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_gas_refinement.py \
  --audit target/tv-full-post-guard-walk \
  --worlds target/tv-integer-cleanup-bytecode-probe \
  --compiler target/tv-pinned-corpus.wa91PI/tv-serial-solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-gas-refinement
```

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `62cbeb2fc00586800d3348138210894ef6a39123e7748f128b7b6cd87d9a5bc5` |
| `target/tv-gas-refinement/solady-weth/refinement.json` | `37f0476499ca7e0c546312a66575fbaa0973f33dcf56e9d304dedb8c3c2c327d` |
| `target/tv-gas-refinement/morpho-blue/refinement.json` | `71b328cf1992eaa4e23b06ab8251e140e950e5009939244541e59e13ad55280c` |
| `target/tv-gas-refinement/child-budgets.json` | `1bbd92a20688ac51df59621639db814aa4433e2ec03a825740ad7d3b9e9f6dc6` |

##### Paid call boundaries in the emitted images

`FundedTrace` composes ordinary EVM transitions over symbolic frame gas.
It tracks the budget needed to admit a path separately from the gas it
ultimately debits. The kernel binds the checked opcodes to the frozen
runtime at each cut. The local proofs accept any gas balance below
2^256 that meets the admission bound. They assume a reached frame
with the checked stack shape and staged memory, Cancun pricing,
a supported depth and the admitted child.

| Boundary | Before and after PCs | Minimum warm gas | Net debit |
| --- | --- | ---: | ---: |
| WETH `permit` recovery | 1542, 1473 | 3,149 | 3,102 |
| Morpho `flashLoan` transfer | 3661, 3598 | 118 | 118 |
| Morpho `flashLoan` callback | 6652, 6477 | 100 | 100 |
| Morpho `flashLoan` repayment | 3161, 3110 | 118 | 118 |

The recovery proof uses the actual `ECRECOVER` precompile and accepts
arbitrary staged signature bytes. The two Morpho token proofs execute
the exact admitted return-true bytecode. These cuts compose the GAS
sample, call admission, forwarded cap, child and resumed parent frame. The callback proof starts at CALL with any
already-sampled gas operand and executes the admitted STOP child. The
kernel checks that an unpaid callback stops before entering the child.
Rust replay uses the original runtime bytes and checks one below the warm
threshold, at the threshold and at 500,000 entry gas. It confirms that
the callback stops at 99 gas and returns success with zero gas at 100.
The generated theorems use only
`propext`, `Classical.choice` and `Quot.sound`.

Rust also checks the whole FlashLoan path with a fixture token that
stores its child GAS reading before returning true. At 500,000 entry
gas both runs succeed with the same log. The original commits 464,473
in token slot zero and the rewrite commits 464,487. Unrestricted
refinement over arbitrary token code therefore fails. The paid cuts
leave the parent invariant from ABI entry to terminal under the stated
policy open, including the callback's earlier GAS sample.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_funded_call_cuts.py \
  --worlds target/tv-integer-cleanup-bytecode-probe \
  --compiler target/tv-pinned-corpus.wa91PI/tv-serial-solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-gas-outline/callback
```

The `target/tv-gas-outline/callback/funded-cuts.json` receipt has SHA-256
`f1c12dd44be548ae8a9a83cde8216dd878f16cf2d9e56aab2195c7493ad3319d`.

##### Symbolic gas and call policies in the emitted images

`CallBudgetProfile` checks all budgets at the eight emitted sites in
the table above. The caller's journal, memory, call input and output
ranges, and live stack tail are symbolic. The proof checks GAS first
where it is adjacent, then charges account access and both memory
expansions, derives the EIP-150 forwarded budget, and executes the
admitted child policy. If the caller exhausts its gas, the boundary
halts. If the child exhausts its gas, the caller resumes with a zero
flag, empty returndata and the retained gas. A funded child returns
its actual reply and the unused forwarded gas.

The policy uses Cancun and zero-value calls. Recovery runs the actual
`ECRECOVER` semantics on arbitrary bytes with a 3,000-gas debit. Both
Morpho token calls use the exact return-true bytecode with a 16-gas
debit. The borrower uses the exact STOP bytecode with a zero debit
and arbitrary callback calldata. The proofs require a reached frame,
the specified operands, a stack and depth within EVM limits, and both
memory expansions within the model's 64 KiB work domain. Runtime bytes
and opcode prices come from the pinned compiler artifacts and its
opcode catalog. The kernel checks the opcode at each bound PC.

Given matched caller state and at least as much gas on the candidate
side, the paired proofs preserve the resumed stack, memory, returndata
and journal, with at least as much gas, when both sampled calls have the
same child funding outcome. The zero-debit callback works with different
request words. The kernel also proves that a source child failure and a
candidate successful call are distinguishable at the boundary. Their
resumed stacks differ at the call flag. A whole-parent proof has to show
what both continuations do with those flags. The callback's earlier GAS
instruction is kernel-checked at both PCs. Symbolic ABI reachability
and the parent continuations remain open for these pairs.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_call_budget_profiles.py \
  --worlds target/tv-integer-cleanup-bytecode-probe \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas
```

The receipt records the compiler, replay, world, runtime and proof
fingerprints and checks the generated theorems' dependencies against
`propext`, `Classical.choice` and `Quot.sound`. Rust replays a valid
WETH signature and four invalid signatures, and Morpho amounts 1, 37
and 257 with callback payloads of 0, 3 and 65 bytes. It compares staged
calldata and the post-call stack, memory, returndata and gas at caller
and child funding thresholds. Root replays cover success, revert and
out-of-gas and compare gas, committed accounts, refunds and logs.
The run checked 240 call-boundary observations and 730 paired root
budgets. The separate gas-observing token stored 464,473 and 464,487
under the two runtimes, outside the admitted child policy.

| Fixture | Before root gas at terminal transition | After |
| --- | ---: | ---: |
| WETH invalid signatures, revert | 6,258 | 6,226 |
| WETH signed permit, success | 50,188 | 50,160 |
| Morpho amount 1, empty payload | 6,293 | 6,279 |
| Morpho amount 37, 3-byte payload | 6,296 | 6,282 |
| Morpho amount 257, 65-byte payload | 6,302 | 6,288 |

The `target/tv-symbolic-gas/call-budget-profiles.json` receipt has SHA-256
`0b522c7a05519ecb4877733f697dfc87eb0b5c145bc318f71c707c18126bdb5d`.

##### Carrying Morpho's callback GAS word to CALL

`SampledRequest` checks the 64 intervening instructions from the GAS
at PCs 6,572 and 6,397 to the CALL at PCs 6,652 and 6,477. For every
execution that follows these fallthrough edges, the stack projection
preserves the GAS word and restores it to the top at CALL. The caller
inputs and gas budget are symbolic. The proof uses the physical
interpreter's stack effects, including the live suffix across stores,
calldata copy, external code size and the conditional guard. The
certificate composes this result
with the zero-value CALL profile and the exact STOP borrower policy,
so the EIP-150 calculation uses the earlier sample and the current
balance. Every step preserves the code image and can only decrease
the parent balance. For a balance that fits a word, the earlier request
covers the full cap after the caller charges. Stack shape, admitted
memory ranges and borrower code are explicit hypotheses. The proof starts
at the emitted GAS instruction and requires the fallthrough path to
complete. The metering proof below accounts for the cost of reaching
that cut and for the no-code guard's early exit.

Rust follows the same physical route at 42 call-boundary observations
with 0-, 3- and 65-byte inputs. A separate gas-reading borrower measures
forwarded balances of 486,615 and 486,629. Replacing the final SWAP7
with SWAP6 breaks the Lean stack-origin check and changes the request
at the original CALL from 494,741 to zero in Rust.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_callback_sample.py \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas/callback-sample
```

The `target/tv-symbolic-gas/callback-sample/callback-sample.json` receipt
has SHA-256 `a54cf9de868437377b02e647820305f221f3d2e35eed2de76d67cfd9ca07d333`.

##### Metering the callback prefix and no-code guard

`MeteredSample.plan` prices the actual emitted instructions on either
route after GAS. The reference run holds the earlier GAS word fixed and
uses the live calldata, stack, memory and journal to determine the
instruction charges. For each successful plan, Lean proves that the
real balance pays exactly those charges to reach the cut, or exhausts
at the first instruction it cannot pay. The proof includes memory
expansion, copy-word charges and warm or cold external-code access.
The taken guard lands at PC 113 and, after two PUSH0 instructions,
executes the zero-cost empty REVERT at PC 116. The terminal equation
requires the two zero stack operands and bounded memory.

Independent Rust replay checked 72 starting budgets across the two
images, both routes and three calldata fixtures. Each threshold was
checked one unit below, exactly at and one unit above it. Lean also
computed the two route debits for the 3-byte snapshot from each
image. The local debit includes GAS and runs up to the CALL cut or
through the zero-cost REVERT.

| Callback payload | Local gas to CALL | Local gas to empty revert |
| --- | ---: | ---: |
| 0 bytes | 304 | 292 |
| 3 bytes | 310 | 298 |
| 65 bytes | 322 | 310 |

The whole-entry certificate below composes these routes with the ABI
entry and the repayment certificate.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_callback_metering.py \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas/callback-metering
```

The `target/tv-symbolic-gas/callback-metering/callback-metering.json` receipt
has SHA-256 `f9e41ce51c552af2a21a19cf5409726ad6d6a81bb7cb2b4ca6af4b6fcff044c0`.

##### Repayment and STOP after the callback returns

`FlashRepayment.parent_exit` composes the metered repayment encoder,
the sampled zero-value token CALL and the parent suffix. The emitted
certificates start at the callback return PCs 6,653 and 6,478, enter
repayment at GAS PCs 3,161 and 3,110, and run through returndata
decoding and the internal return to STOP PCs 2,200 and 2,162. The
theorem keeps the post-callback frame and gas symbolic. It requires
the two checked route plans, staged call memory and the exact
return-true token policy.

A funded repayment returns the word one with a 16-gas child debit.
When the caller can afford CALL and the child is short, the available
budget is less than 16, so the EIP-150 reserve is zero. The token
exhausts that budget and the parent resumes with a zero flag, empty
returndata and zero gas. The immediately following RETURNDATASIZE
then exhausts the parent. The combined theorem covers any shortfall
in the encoder, the call or the suffix. At the full threshold it
halts with empty success and the exact terminal journal and gas.

Rust replay checked 66 budgets across both images and three input
fixtures. It checked the exact repayment payload, the flags and
returndata on either side of child funding, and rollback of the
root log on exhaustion. Lean also certified the encoder and suffix
debits on the 3-byte replay snapshots from both images.

| Callback payload | Encoder debit | Repayment debit | Suffix debit |
| --- | ---: | ---: | ---: |
| 0 bytes | 286 | 118 | 228 |
| 3 bytes | 283 | 118 | 228 |
| 65 bytes | 283 | 118 | 222 |

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_flash_repayment.py \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas/flash-repayment
```

The `target/tv-symbolic-gas/flash-repayment/flash-repayment.json` receipt
has SHA-256 `7faf121614be544bb2cb9ab399ccb5c6f62148a685b5555bc97f6b79380f49c2`.

##### Morpho ABI entry through callback and repayment

`FlashEntry` composes the actual PC-zero dispatcher and ABI decode,
the first return-true token transfer, the log and callback GAS sample,
the STOP borrower, and repayment through the final STOP. The no-code
route uses the same entry and transfer proof and ends at the empty
REVERT. The generated theorems quantify over the ABI asset, amount,
payload, parent journal and gas. They require successful checked
plans for the indicated routes and the explicit child policies.
The kernel checks each stage through the interpreter, including
out-of-gas before or inside the first token call. On the funded path
it checks the exact terminal bytes, journal and remaining gas.

Lean computed the ABI-to-first-call and first-return-to-callback
charges for both 3-byte snapshots. Rust replayed the normal and
no-code routes at their exact thresholds for three payload sizes.
The original charges 5,257 gas from ABI entry to the callback GAS
cut in those fixtures. The rewrite charges 5,243. Establishing
matching checked plans and journals for the two images over the full
symbolic input domain remains a refinement obligation.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_flash_abi.py \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas/flash-abi
```

The `target/tv-symbolic-gas/flash-abi/flash-abi.json` receipt has SHA-256
`5d8cd6d4344541b59be0e4633c15de15a4c88baf7223b56c0994cc06b354a1dc`.

##### WETH permit ABI entry through recovery

`PermitRecovery` composes the PC-zero ABI route, its physical
`GAS; STATICCALL`, the Cancun recovery precompile, and the emitted
parent continuation. The paid call uses the actual recovery function.
Its checked continuations end at the invalid-permit revert
(`0xddafbaef`) or at STOP after the nonce write, allowance write and
Approval log. The write proof computes warmth, original and current
storage, refunds, and the 2,301-gas SSTORE admission floor.

The kernel checks these routes for symbolic ABI words, journals and gas
budgets, under the checked plans and call-site hypotheses. Below the
recovery funding threshold, EIP-150 can leave at most 47 gas after the
call. The checked failure suffix costs 51 gas in the pinned fixtures,
including the valid signature when recovery runs short. The general
`FlashEntry.OutOfGas.rollback` lemma restores the entry journal on every
certified out-of-gas execution.

Rust replay checked each threshold and all 160 mixed-funding pairs
across four invalid signatures and one signed permit.

| Pinned route or cut | Before minimum gas | After minimum gas |
|---|---:|---:|
| Fund recovery | 6,254 | 6,222 |
| Return invalid-permit revert | 6,258 | 6,226 |
| Complete signed permit | 50,188 | 50,160 |

At 50,188 gas, Rust observed identical storage, logs, refund and output.
The rewritten runtime retained 28 gas. Lean independently computed the
signed continuation charges, both writes, and the log from Rust
snapshots at recovery return and the allowance write. Those numeric
checks take the snapshot stack and memory as inputs. The symbolic
theorem checks the connecting routes when supplied with executable
plans. The paired route checker below derives these for concrete entry
states. A universal observation theorem remains open.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_permit_abi.py \
  --world target/tv-integer-cleanup-bytecode-probe/solady-weth \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-symbolic-gas/permit-abi
```

The `target/tv-symbolic-gas/permit-abi/permit-abi.json` receipt has SHA-256
`8147735262ac302111479997111c1d5eb9107247c5e1be9bd2d2e8169faf1f1b`.

##### Paired ABI route discovery and all-budget guard refinement

`AbiRefinement.check` starts at PC zero on each emitted image. It takes
the ABI bytes, journals, Cancun environment and initial gas and follows
the reached instruction edges. The call policy binds the actual stack
operands and target code. It admits recovery and the two stores for WETH
and the return-true token, sampled borrower call and repayment for
Morpho. A route may finish early at a guard or at exhaustion.
`Pair.refinement` proves the accepted pair in the ordinary EVM
interpreter through root settlement. The comparison includes status,
returndata, committed accounts, logs, refunds and residual gas.

The serial Rust replay matched the executable Lean checker on 77 WETH
input-and-gas pairs and 61 Morpho pairs before the memory-extent check.
WETH includes malformed and expired calldata, invalid signatures, and
signed permits with fresh, cold overwritten, warm overwritten and warm
unchanged allowance slots. Morpho includes malformed calldata, zero
assets, and three payloads with the admitted borrower or the no-code
guard. Both of Morpho's paired checkers reject the extra borrower
containing `GAS; POP; STOP`. Rust confirms it can execute successfully
outside the exact STOP policy.

For the two pinned early guards below, Lean separately kernel-checks
every emitted route segment and relates both artifacts for **all
initial gas budgets**. The theorem covers preserved revert bytes and
rollback, including gas between the two admission thresholds.

| Guard | Original threshold | Rewrite threshold |
| --- | ---: | ---: |
| WETH expired permit | 539 | 498 |
| Morpho zero assets | 443 | 423 |

The guard theorems specialize calldata and journals.

`AbiRefinement.checkSuccess` discovers each funded route once and passes
the exact admission threshold, net debit and terminal journal to
`SuccessfulPair.refinement`. Given an accepted pair, the kernel proves
refinement for every initial gas balance below `2^256`, including root
rollback below admission. Reaching STOP must consume the full event
schedule.

For WETH, `PermitRefinement.route` expresses the admission and debit of
the physical path using the recovery debit, both store quotes and the
cumulative ordinary costs. `PermitRefinement.bounds` compares those
budgets for every common recovery and store price. Its premises are
four inequalities on ordinary costs through the effect cuts and STOP.
The kernel checks those inequalities for the emitted cold and warm
routes sampled by the replay. Two more theorems connect the shared
write operands and approval event to exact storage prices and committed
observations for arbitrary journals equal after erasing root code.
They include original and current storage, warmth, signed refunds, and
any existing logs. They allow the two store keys to alias.

| Signed WETH fixture | Original admission / debit | Rewrite admission / debit |
| --- | ---: | ---: |
| Fresh allowance | 50,188 / 50,188 | 50,160 / 50,160 |
| Cold overwritten allowance | 33,088 / 33,088 | 33,060 / 33,060 |
| Warm overwritten allowance | 28,988 / 28,988 | 28,960 / 28,960 |
| Warm unchanged allowance | 26,615 / 26,188 | 26,584 / 26,160 |

For Morpho, `SlotCarry.decoded` proves that replacing a distinguished
stack word changes only its output stack position across each admitted
instruction. The check follows the actual decoder, maintains stack
admission, and rejects an instruction that consumes or duplicates the
word. `SlotCarry.scan` lifts that theorem to the exact metered prefix.
It uses the journal and other operands of the reached path, so changes
to the sample leave its charge and successor state unchanged up to
the tracked slot. At CALL, the STOP policy accepts every requested
amount and returns the entire forwarded balance. The resumed frame,
journal and net debit consequently agree for all sample words.
The route theorem instantiates this with the real GAS result at each
starting balance. The executable checker then composes both token
calls and checks committed effects and ordered admission and debit.

Lean independently checks the tracked slot across the 64 instructions
at each pinned GAS-to-CALL interval. Rust checks the requested word
at 100,000 and 500,000 starting gas. Changing the last `SWAP7` to
`SWAP6` changes the actual request from 494,741 to zero in Rust, and Lean
rejects its arrival in slot zero. The three successful payloads cost
6,293 / 6,279, 6,296 / 6,282, and 6,302 / 6,288 gas, respectively.
For each pair admission equals debit.

The paired callback checker binds the 64 instructions between GAS and
CALL directly in both byte images. It checks matching opcodes, PUSH
operands and physical positions. It runs the data operations once from
a common live state and journal. The model checks each image's
fallthrough at JUMPI and carries the actual sampled word without
evaluating it as data. The shared proof covers dynamic calldata copy,
memory expansion, account access and stack admission. At CALL, the
STOP borrower returns the forwarded balance. Both images therefore
reach the same live parent state up to runtime image and continuation
PC, with the same debit for all incoming gas and enough interpreter
work fuel. The proof starts at the reached GAS frames.

Rust checks the live stack, memory and returndata at the sample, CALL,
and resumed parent with three callback payload lengths. It finds
equal callback debits of 404, 410 and 422, while the request words
differ between the two images. The altered SWAP loses both the
sample-position proof and the shared physical-prefix certificate.
The `target/tv-symbolic-abi/morpho/callback/callback-sample.json`
receipt has SHA-256
`40d4ba266b407d96ecb0a78ccea95123b0b03d36307480bfde904aa8de9bb779`.

The paired ABI route now composes from PC zero through the transfer,
borrower callback, repayment and final STOP in both emitted images.
The certificate follows the real branches and carries relocated return
addresses in checked stack slots. The address-mask window has a
symbolic proof for a canonical asset word on the nonzero-amount route.
It costs 39 gas before the rewrite and 25 after. Each remaining segment
has the same charge on both images, including the two return-true token
calls and the STOP borrower. The composed certificate derives the
14-gas debit reduction and agreement of the committed effects.

`MorphoFlashPair.refines` quantifies over the asset, amount, payload,
environment, shared initial journal and every word-sized starting gas
balance. A successful reference-route check and sufficient interpreter
work fuel are premises. The reference check uses the actual Cancun
opcode table and byte images, including the zero-value call operands,
return-true token code and STOP borrower code. The two frames have
their own running images. Each image rolls back the root on out-of-gas
below its admission threshold. Different call policies and other ABI
routes have separate obligations.

The kernel checked the composed theorem with `propext`,
`Classical.choice` and `Quot.sound`. Rust replay independently
confirmed identical committed effects and the 14-gas decrease for
payloads of 0, 3 and 65 bytes. The checks included the budgets
immediately below, at and above each image's success threshold.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_flash_abi.py \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue \
  --compiler "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-symbolic-abi/morpho/flash-route
```

The `target/tv-symbolic-abi/morpho/flash-route/flash-abi.json` receipt
has SHA-256
`ef0e79d6777bb45eb63d74de5eede09387b8882fb68705bc50099b66658ca5ce`.

The shared byte-memory model now admits 4 MiB. Lean proves that the
maximum memory charge payable from empty memory under the replay
budget fits that bound. The executable slice reader traverses the
requested range once and is kernel-proved equal to the indexed reader.
The Morpho extent check now matches Rust with 65,376 callback bytes
at seven budgets, including the 26,806 and 26,792 success thresholds
and rollback below them. At 500,000 starting gas the two images have
identical effects and 473,194 and 473,208 gas remaining.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_abi_refinement.py \
  --worlds target/tv-integer-cleanup-bytecode-probe \
  --compiler target/tv-pinned-corpus.wa91PI/solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-abi-refinement/final-symbolic
```

The `target/tv-abi-refinement/final-symbolic/abi-refinement.json`
receipt has SHA-256
`c45b71885f02b85bd1ec04d49884a373225041c11ebafd7b89f2e594669e09b7`.
It records the compiler, Rust replay, runtime, model and input
fingerprints, plus the kernel axiom reports and replay observations.
Run `check_flash_abi.py` with the pinned Morpho world and output
`target/tv-abi-refinement/flash-budget` to check the paired conditional
FlashLoan proof. Its `flash-abi.json` receipt has SHA-256
`bbed0719809b6b89c00006f54048b77a78c88fab7cb932aed7eb5c9b17d1f379`.

##### Symbolic WETH permit refinement

The paired permit theorem binds each raw Cancun runtime at PC zero and
checks every emitted instruction through recovery, both SSTOREs and
the approval LOG3. The decoded guard premises describe a zero-value,
writable permit call with a complete head, canonical address and v
words, an ordinary permit allowance and an unexpired deadline. The
modeled recovery account has empty code and the call depth permits
entering the precompile. The proof takes symbolic calldata, block
context and journals that agree up to the two running images.

The two routes independently construct the same 128-byte recovery
request from calldata, the current nonce, chain ID and executing
address. Lean proves that the modeled precompile returns either no
bytes or one 32-byte word. It compares the actual owner check on both
images. Funded mismatches reach the same custom-error REVERT and
restore the entry journal. For empty returndata the comparison reads
the retained digest from memory. If it equals the owner, execution
continues with the actual allowance key derived from the retained
scratch word. If the precompile returns the owner's word, the signed
route uses the key derived from that word. Both successful routes have
equal writes and approval logs across the two images. The storage
price comparison includes aliasing, original and current slot values,
warmth and signed refunds.

The combined route theorem applies to every word-sized starting budget.
A short precompile returns at most 47 gas to the caller. The proof
covers both branches of the resulting owner comparison. One branch
exhausts before reaching REVERT, and the other exhausts before paying
the nonce SSTORE sentry. The executor restores the initial journal
on exhaustion.

Earlier ABI rejection paths retain their separate path-local checks.
Independent Rust replay supplies the candidate PCs and checks a signed
permit, an invalid signature returning empty data and a changed signed
amount returning a different 32-byte word. Lean checks each successor
against the actual byte. The conditional empty-return success branch
is kernel-checked and has no concrete signature fixture in this replay.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_permit_symbolic.py \
  --world target/tv-integer-cleanup-bytecode-probe/solady-weth \
  --compiler "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-symbolic-abi/permit-recovery
```

The paired proof uses `propext`, `Classical.choice` and `Quot.sound`.
The Rust signed fixture succeeds at 50,188 and 50,160 gas, respectively.
Both rejection fixtures reach REVERT at 6,258 and 6,226 gas,
respectively, with the same four error bytes.
The runtime captures and reflected Cancun opcode table supply the
definitions checked by the theorem.
The `target/tv-symbolic-abi/permit-recovery/permit-symbolic.json`
receipt has SHA-256
`6d9642ac28874c2d205f6b57876977ec67d4800ede2c131e71b4352427aea89f`.

#### Authorization gas witnesses

The Morpho authorization fixture independently runs each suffix-emitted
constructor with the same owner, preserves its storage, and uses its
returned runtime and domain separator. At 2,000,000 initial gas, the Rust
EVM confirms that a valid signed authorization produces the same nonce
and authorization writes and the same two logs. A malformed boolean word
and an invalid signature both revert with the original storage and no logs.

| Calldata | Before gas remaining | After gas remaining |
| --- | ---: | ---: |
| Valid signed authorization | 1,947,526 | 1,947,555 |
| Boolean word `2` | 1,999,696 | 1,999,696 |
| Invalid signature | 1,973,646 | 1,973,675 |

For the valid signature, Lean checks both emitted paths from PC 0 to the
`ECRECOVER` static call at PCs 7140 and 6946. It checks identical 128-byte
inputs and an increase in requested gas from 1,976,883 to 1,976,912. For
the malformed boolean, Lean checks both complete runs and their exact
observation equality, including storage, logs, refund and remaining gas.
The combined theorems use `propext`, and the trace theorems also use
`Quot.sound`. The initial monolithic signed-path kernel trace reached the
signature precompile and exceeded its 2 GiB limit.

The 152-file manifest at
`target/tv-integer-cleanup-authorization-replay/sha256.txt` fingerprints
the emitted bytes, captures, fixtures, executables, Rust results and
Lean certificates. Its SHA-256 is
`750d9b4a090f501d072029de6e307783e3edc9f04fdaa90623d0c14c7a6d9280`.

#### Successful signed authorization from emitted entry

The segmented replay checks the concrete `ECRECOVER` request from the
same two Cancun runtime images. The kernel checks field powers and scalar
multiplications in segments of at most eight iterations. The split lemmas
compose those segments in the existing arithmetic. Lean then checks
normalization and Keccak address derivation, including the exact return
bytes. The computation cache matches the precompile address and every
input byte. Its equality theorem reduces the cached interpreter step to
the ordinary evaluator, including fork admission, gas and output handling.

Lean checks 79 before and 76 after trace segments from PC 0 with the same
calldata, initial accounts and 2,000,000 gas. Both traces succeed with
empty return data, zero refund, the same two storage writes and the same
two logs. The optimized image leaves 1,947,555 gas, 29 more than the
original. The trace and recovery theorems use `propext` and `Quot.sound`.
The concrete outcome comparison and gas difference use no axioms.
The pinned Rust EVM independently confirms each complete observation.

This certificate covers the signed fixture's initial world, gas budget
and fork. Arbitrary-input MIR-to-bytecode correspondence and gas
refinement across the `ECRECOVER` invocation remain open. The signed
fixture leaves the saved corpus tally at 2,123 of 2,228.

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `54f99ceb91b045173b4fe1c5db88a302ddb69216d475e44f79ef98f20efa0b6a` |
| Independent Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| `target/tv-integer-cleanup-current/signed-replay.json` | `2224777738a73d2b2a81a462be0716ee3a3b4f29f606c0a05aaa720a5b46c464` |
| `target/tv-integer-cleanup-current/signed-sha256.txt` | `3a209b335f24d087b1ddc32ecac947c3cc0fefc6e92d41ce8f6c38938b5f8b83` |

### Full corpus after guarded MIR effect proofs

The serial audit at `cb7b029051` ran `evaluate --all --timeout 3 --seed 0`
with the pinned compiler and replay executable. The 2,228 capture IDs bind
identical source records and raw IR hashes in both full runs. The checker
fingerprint stayed constant. The pinned inputs and baseline ABI, creation
bytecode and runtime bytecode hashes match the previous audit for all three
contracts. Capture compilation emits the same outputs as plain compilation.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Pinned Rust replay | `e829627c74937c09a8d331602150c67b642f96a359bb2116110e507093b1a9df` |
| Lean checker on 4.34.1 | `f0296ae9ec37500fe0fdf02ace855911e4c494b65964229923f13cf5a5c9f944` |
| Corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Complete results.json | `af462e2894fc26200bd23b5e7aaee8cc6f07bdbbce3d26927a3104897bf4cfc6` |
| Comparison with previous full run | `e357a79cd47137bb73b07f79d6310d2b68bbe6f7c17d7f18d4f7350fc692d36e` |

| Contract | Input SHA-256 | ABI and bytecode SHA-256 |
| --- | --- | --- |
| Solady WETH | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `5e5fb3a0613c6ec21d8b61be398fc1ee325fcce75b144d13107356276d288213` |
| Morpho Blue | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `8ef2219d25d2b256dad76949a880ba655074bee6eb7f53bdf38e14381f43d8a0` |

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 268 | 36 | 26 | 0 |
| OpenZeppelin ERC20Mock | 372 | 299 | 36 | 37 | 0 |
| Morpho Blue | 1526 | 925 | 430 | 171 | 0 |
| Total | 2228 | 1492 | 502 | 234 | 0 |

| Pass | Total | Verified | Unsupported | Timeout | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| evmir `block-cse` | 10 | 4 | 5 | 1 | 0 |
| evmir `block-layout` | 368 | 299 | 68 | 1 | 0 |
| evmir `cfg-simplify` | 7 | 5 | 2 | 0 | 0 |
| evmir `cfg-simplify-early` | 291 | 136 | 150 | 5 | 0 |
| evmir `compact-pushes` | 118 | 74 | 44 | 0 | 0 |
| evmir `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| evmir `dce` | 2 | 0 | 0 | 2 | 0 |
| evmir `inline-returns` | 14 | 7 | 6 | 1 | 0 |
| evmir `late-word` | 19 | 0 | 19 | 0 | 0 |
| evmir `loop-layout` | 29 | 27 | 2 | 0 | 0 |
| evmir `outline` | 7 | 1 | 6 | 0 | 0 |
| evmir `peephole-early` | 35 | 11 | 24 | 0 | 0 |
| evmir `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| evmir `reorder-pushes` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-normalize` | 5 | 0 | 5 | 0 | 0 |
| evmir `stack-reschedule` | 17 | 0 | 17 | 0 | 0 |
| evmir `tail-merge` | 49 | 45 | 3 | 1 | 0 |
| evmir `terminal-dedup` | 124 | 106 | 18 | 0 | 0 |
| mir `byte-run-loads` | 14 | 14 | 0 | 0 | 0 |
| mir `call-cleanup` | 1 | 0 | 0 | 1 | 0 |
| mir `cfg-simplify` | 144 | 121 | 0 | 23 | 0 |
| mir `check-elim` | 7 | 2 | 4 | 1 | 0 |
| mir `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| mir `cse` | 48 | 39 | 3 | 6 | 0 |
| mir `dce` | 86 | 69 | 0 | 17 | 0 |
| mir `dead-arg-elim` | 11 | 0 | 11 | 0 | 0 |
| mir `egraph` | 116 | 92 | 0 | 24 | 0 |
| mir `evm-inst-schedule` | 32 | 0 | 14 | 18 | 0 |
| mir `function-dce` | 3 | 0 | 0 | 3 | 0 |
| mir `indvar-simplify` | 2 | 0 | 2 | 0 | 0 |
| mir `inline` | 58 | 29 | 12 | 17 | 0 |
| mir `integer-cleanup` | 35 | 23 | 12 | 0 | 0 |
| mir `jump-threading` | 52 | 42 | 6 | 4 | 0 |
| mir `licm` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-abi` | 65 | 58 | 2 | 5 | 0 |
| mir `lower-abi-encode` | 16 | 15 | 0 | 1 | 0 |
| mir `lower-alloc` | 19 | 11 | 7 | 1 | 0 |
| mir `lower-arithmetic` | 16 | 9 | 7 | 0 | 0 |
| mir `lower-builtins` | 6 | 5 | 1 | 0 | 0 |
| mir `lower-checks` | 31 | 31 | 0 | 0 | 0 |
| mir `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| mir `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| mir `lower-immutables` | 1 | 0 | 1 | 0 | 0 |
| mir `lower-integers` | 55 | 54 | 1 | 0 | 0 |
| mir `lower-mapping-slots` | 32 | 22 | 10 | 0 | 0 |
| mir `lower-memory-objects` | 27 | 27 | 0 | 0 | 0 |
| mir `lower-memory-zero` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-slices` | 1 | 1 | 0 | 0 | 0 |
| mir `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| mir `memory-dse` | 10 | 3 | 6 | 1 | 0 |
| mir `memory-dse-unread` | 1 | 1 | 0 | 0 | 0 |
| mir `merge-aborts` | 42 | 7 | 20 | 15 | 0 |
| mir `place-reads` | 33 | 32 | 0 | 1 | 0 |
| mir `sccp` | 12 | 9 | 2 | 1 | 0 |
| mir `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| mir `specialize` | 1 | 0 | 0 | 1 | 0 |
| mir `spell-width-tests` | 38 | 31 | 0 | 7 | 0 |
| mir `storage-dse` | 10 | 10 | 0 | 0 | 0 |
| mir `storage-promotion` | 12 | 12 | 0 | 0 | 0 |
| mir `word-sequence` | 6 | 1 | 4 | 1 | 0 |
| mir `word-sequence-early` | 1 | 0 | 1 | 0 | 0 |

The verified count rose by 94. The previous full run overlapped separate
Foundry builds, so some status changes reflect wall-clock load. The distinct
strict-budget gates remain applicable to the same capture IDs.

MIR `merge-aborts` has 35 unverified captures and `evm-inst-schedule` has 32.
The next coverage work starts with `evm-inst-schedule`. An offline comparison
of the frozen source pairs finds 31 schedules that preserve the order of
stateful operations after treating immutable frame reads as total actions.
One schedule also permutes `SLOAD` requests and needs a storage-read and
slot-warmth proof. These shape checks guide the next certificate.

### Strict MIR instruction-scheduling audit

The serial `evaluate --all --require-verified --pass evm-inst-schedule
--timeout 15 --seed 0` gate verifies all 32 captures. It uses the same IDs,
raw IR, compiler executable, pinned inputs and ABI and bytecode fingerprints
as the full audit. Each of the three contracts also has identical ABI,
creation bytecode and runtime bytecode between plain and capture compilation.

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 2 | 2 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 8 | 8 | 0 | 0 | 0 |
| Morpho Blue | 22 | 22 | 0 | 0 | 0 |
| Total | 32 | 32 | 0 | 0 | 0 |

For 31 captures the kernel moves each matched SSA action only over actions
with disjoint writes and no read-after-write or write-after-read dependency.
At least one side of each swap must be total and state-independent. The
calldata-size, calldata-load and address cases use checked equations for
immutable frame reads. The block simulation covers all logical work bounds
and retains ordered requests, operands, branches and failing shared handlers.
It checks rescheduled reachable bodies and equality of unchanged supplied
function tables. Parser/schema export, local SSA alignment, descriptor
interning and scalar classification remain trusted. Actual gas samples,
child outcomes, physical gas and backend placement remain separate premises
or proof obligations.

Morpho `idToMarketParams` changes the order of five `SLOAD`s. The direct
typed-interpreter proof keeps byte memory symbolic while proving bounds for
each aligned constant access. Slot warmth preserves the account snapshot
and logs. The kernel compares the complete outcomes over arbitrary initial
account state, calldata and aligned memory up to 64 KiB. Its terminal
observation includes returned bytes and persistent state, with transaction
warmth discarded. Physical gas remains unpriced at this MIR boundary.

The regression reorders immutable reads and then swaps two writes to the
same slot. Lean and independent Rust replay agree on the changed slot for
the invalid permutation. A separate regression checks the storage-read case
over symbolic caller memory.

| Artifact | SHA-256 |
| --- | --- |
| Lean checker on 4.34.1 | `efdb46315e26f88af88f22bca42c19e2dd3e61b71da2ba8294b3b567f7456a02` |
| Strict schedule results | `3b5d26042e2241d1ecf74c3312b6c7bbe9baf267ddd74d852ef9ac429720d52e` |

#### Emitted Morpho getter with scheduled storage reads

Re-importing the final lowered MIR emitted an 8,656-byte scheduled runtime.
The pinned Solidity compilation emits 8,463 bytes. Final lowered MIR text
round-trip correspondence remains open. Replaying the earlier integer-cleanup
snapshot through the canonical suffix with the final schedule enabled
reproduces the pinned creation and runtime bytecode exactly. Running the same
suffix without the final schedule emits the comparison runtime of 8,412
bytes. The kernel also proves the recaptured `idToMarketParams` MIR pair
from this compilation, whose raw snapshot hashes differ from the frozen gate.

The Rust EVM follows the actual emitted `SLOAD`s from ABI entry. On a market
with five populated slots it observes offsets `0, 1, 2, 3, 4` before and
`1, 2, 3, 4, 0` afterward. Both images return the same five words and
preserve persistent state and logs. The scheduled runtime saves three gas
with cold or warm slots. Selector-only calldata reverts with empty data
and identical gas on both images.

Lean checks both complete emitted runs for the cold fixture at 500,000
initial gas, including the returndata, persistent state, refund, logs and
remaining gas. The joined kernel theorem establishes `.refine` and rejects
`.exact` on that fixture. Its only axiom is `propext`. The byte execution
trace theorems also use `Quot.sound`. The result covers this calldata and
initial world. Arbitrary-input emitted correspondence remains open.

The 80-file manifest at `target/tv-mir-schedule-emitted-bound/sha256.txt`
binds the two sets of MIR captures, the compiler and replay executables,
the emitted images, the fixtures and the Lean and Rust results. Its
SHA-256 is `1e30192c0193d1a0b6d0a961193ee2461dcb0e19c9d8d3ec1629b72715dfd22d`.

### Strict MIR abort-merge audit

The serial `evaluate --all --require-verified --pass merge-aborts --timeout 15
--seed 0` gate verifies all 42 captures. The capture IDs, raw IR, compiler,
inputs and outputs match the full audit. Plain and capture compilation produce
identical ABI, creation bytecode and runtime bytecode for all three contracts.

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 8 | 8 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 9 | 9 | 0 | 0 | 0 |
| Morpho Blue | 25 | 25 | 0 | 0 | 0 |
| Total | 42 | 42 | 0 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `40477c000c14bf2cae99a292f93b28dae58a484a42b7d83d6081027424b11c06` |
| `target/tv-mir-abort-merge-final/results.json` | `60ebb357a13b2ccde16d126e36d820c8cf37b6eeb0b1a6ee638cadbaaca53fa0` |

Thirty-five captures use the abort-merge certificate. The kernel checks that
the actual combined condition rejects exactly when any source condition
rejects. The chain theorem relates early exit to deferred rejection for any
total stages and any continuation observing rejection or the completed frame.
The remaining seven captures use the existing typed jump-chain certificate.

The typed exporter and host checks bind the stages to the unchanged actions,
SSA operands and shared terminal in each selected function and its reachable
direct and tail callees. The importer checks that the speculated stages have
no other entry and that the terminal cannot read their local definitions.
Three captures require defined layout bindings shared by both runs. Lean
checks the immutable heap-floor equation for Morpho's `extSloads` and its
dispatcher and the constructor-range equation for the ERC20Mock constructor.
The guard-chain partition, SSA correspondence and totality classification
remain trusted. The proof uses shared handler replies, including gas and code
observations. Physical out-of-gas thresholds and backend placement remain open.

Replacing the merged `or` with `and` removes its certificate. Lean and the
independent Rust MIR interpreter agree on the counterexample. With zero call
value and empty calldata, the original rejects while the changed guard lets
the function stop successfully.

#### Coverage across saved audits

Joining the full census to saved retries by capture ID gives 1,912 distinct
verified records. Each capture ID binds the region descriptor and both raw IR
hashes. The join requires the same corpus manifest, compiler inputs, ABI and
bytecode outputs, and excludes runs with the optional valid-heap or supplied
interaction modes. Matching the standalone layout and compact-PUSH proofs by
both raw IR hashes and reachable label adds another 111 records.

| Contract | Captured | Saved proof | Uncovered by this join |
| --- | ---: | ---: | ---: |
| Solady WETH | 330 | 320 | 10 |
| OpenZeppelin ERC20Mock | 372 | 353 | 19 |
| Morpho Blue | 1526 | 1350 | 176 |
| Total | 2228 | 2023 | 205 |

This join uses multiple checker revisions, proof budgets and scopes. The
single three-second run remains at 1,492 verified. Among the remaining records
in the join, EVM IR `peephole-early` has 24 and MIR `cfg-simplify` has 23.

### Pinned EVM peephole audit

The serial `evaluate --all --pass peephole-early --timeout 25 --seed 0`
run verifies 34 of 35 captures. All capture IDs, raw IR hashes, compiler
inputs and output fingerprints match the full audit. ABI and creation and
runtime bytecode match between plain and capture compilation.

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 3 | 3 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 4 | 4 | 0 | 0 | 0 |
| Morpho Blue | 28 | 27 | 1 | 0 | 0 |
| Total | 35 | 34 | 1 | 0 | 0 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `c53d90bc1d4709a8bcc84751f5f21627bca8a0645530f4cb0c5f65cbd35d6b90` |
| Independent replay with constructor window export | `857e527dae753105ba83cbf5e55d8632d5062699d3dbfecbc643d03879d24008` |
| `target/tv-peephole-audit-first/results.json` | `9ee70244cf384eb3c8cef8b0aa0c67747614b4192808110a6bb349155fd597e1` |
| `target/tv-peephole-morpho-paired.json` | `05fffa18c73a53a4af8eb82869a47fa5131e55eb9e862b25fa4ad9bc6459dd69` |

The kernel checks the matched scalar windows on every stack under the
1024-word limit. At conditional consumers it compares the taken label and
complete outgoing stack. That proves the zero-test elimination, subtraction
guard, and adjusted comparison bound without requiring equality of the
consumed condition word. The proof retains ordered effect requests and
charges. For every original success the target reaches the same exit with
the same stack and world and at least as much gas. This policy leaves
source failures unconstrained. Shared prefixes preserve their full source
instruction list and may halt before the window. The typed export, renderer,
shared executor and continuation bindings remain trusted.

The constructor window exports the recognized `PUSH` / `CODESIZE` / `SUB`
argument-length computation and binds both assembled images to the declared
data end. The local proof charges a shared reply and checks the two scratch
slots. It proves the folded extent under that shared argument-length and
charge binding. ERC20Mock's packed word rewrite proves exact gas into the
shared `SSTORE` continuation.

Morpho `bb111` retains an immediate `GAS` / `CALL` continuation. The default
audit leaves it unsupported. The separate `--interaction-trace` check
proves the changed stack window up to the common tail with paired downstream
gas observations and outcomes as a premise for using that tail. The local
kernel theorem ends before `GAS` and does not equate the real child budgets.

Independent bytecode replay starts from the pinned `createMarket` ABI input
with 500,000 gas and the stateful IRM that writes slot 7 and returns a word.
The images assemble the complete captured EVM IR with later passes disabled
and both immutable pushes bound to the same 32-byte fixture word. A third
image starts from the original capture and replaces only `bb111` with the
actual rewritten block. All three runs send the same 356 bytes to the same
IRM with zero value. They commit the same storage and event on this fixture.

| Image | Physical CALL PC | CALL gas operand | Gas at exit |
| --- | ---: | ---: | ---: |
| Before peephole pass | 3218 | 371752 | 346993 |
| After complete peephole pass | 3203 | 371764 | 347005 |
| Only `bb111` changed | 3216 | 371758 | 346999 |

The isolated change raises the gas operand by six. The independent replay
result in `target/tv-peephole-morpho-emitted/result.json` binds the originals,
the fixture, the laid-out inputs and the three byte images. Its SHA-256 is
`6a23efa0bafc7edde25a270e549f8418bff8af3cd35ea4e66f38090019aa3ce2`.
The altered-guard regression independently checks the failure mode. Replacing
the consumed calldata-size condition with zero changes a taken revert to a
successful fallthrough for one byte of calldata. Lean and the Rust replay
agree on both outcomes.

The explicit prefix fallback applies the post-precompile admission check
to a shared preamble that reads code or invokes messages. The two negative
fixtures exercise a `CODESIZE` read and `STATICCALL` to an ordinary address.
Both lack the correspondence needed for the explicit prefix certificate.

This audit adds 23 verified capture IDs to the preceding saved coverage
join, bringing it to 2,046 of 2,228. The paired-only result stays outside that
total.

### Pinned EVM late-word audit

The serial `evaluate --all --pass late-word --timeout 20 --seed 0` run
verifies 17 of 19 captures by default. All 19 come from Morpho Blue. Their
capture IDs and both raw IR hashes match the full audit, as do the compiler
and pinned input fingerprints. Plain and capture compilation produce
identical ABI, creation bytecode and runtime bytecode for all three
contracts.

| Captured | Verified | Unsupported | Timed out | Failed |
| ---: | ---: | ---: | ---: | ---: |
| 19 | 17 | 2 | 0 | 0 |

The kernel checks that the independently exported instruction lists expand
from the same edits and common instructions. Each edit replaces the low mask
with a left shift followed by a right shift with the same literal count.
The word identity holds for all 256-bit input words and shift counts. The
stack proof retains each original success, including the full outgoing stack
and resolved conditional edge. It composes across shared dynamic requests
by comparing the charge accumulated before each effect. The 17 default
certificates cover 24 mask replacements and ten `SSTORE` admissions in five
windows. Each storage write checks the fork-selected EIP-2200 sentry before
the shared handler supplies its price and state update. Original failures
remain unconstrained. The source exporter, opcode renderer, shared handler
binding and remaining code placement stay trusted.

The storage regression runs the real compiler rewrite ahead of a cold no-op
store. At 2,322 input gas the original reaches the sentry with 2,300 gas and
runs out of gas. The rewritten code arrives with 2,302 gas and succeeds.
Independent Rust replay confirms both outcomes. Replacing the shift count
of 96 with 97 changes the stored word at a funded entry. Lean and Rust
agree on that counterexample.

The two remaining blocks reach `GAS` before `CALL` in `bb111` and before
`STATICCALL` in `bb407`. The explicit `--interaction-trace` proofs verify
both instruction windows up to those continuations. Their premise for
composition is paired downstream gas observations and child outcomes.
These results leave the default unsupported count unchanged.

Independent Rust replay assembles the actual Morpho EVM IR captures with
later passes disabled and binds both immutable pushes to the same 32-byte
fixture word. It also assembles the original capture with only `bb111`
replaced. On the 500,000-gas `createMarket` input, that isolated replacement
raises the gas operand at PC 2458 from 371,664 to 371,672. An IRM fixture
that writes a fixed word produces the same call input, storage and event on
both images. A second local IRM fixture stores its own `gasleft()` in slot
7. It records 363,296 on the original and 363,304 on the isolated rewrite.
This observed storage difference shows why call composition needs a premise
on the child. The local Lean window proof ends before the `GAS` instruction.

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `bab058ba6f7a7ac6cc457d3fcc6be9203c8116177d955ea4fd692da97770ca2d` |
| Independent Rust replay | `857e527dae753105ba83cbf5e55d8632d5062699d3dbfecbc643d03879d24008` |
| `target/tv-late-word-final/results.json` | `5ad4f4c047d9154aafff116773085e9d0169818b2190a0ee559613e6e8e7d420` |
| `target/tv-late-word-paired-final/bb111.json` | `73a82575bc24b808d76bdde376ab659325842cea7413425124c259d6b06f43bc` |
| `target/tv-late-word-paired-final/bb407.json` | `c7700820f26558b17e0fccc2be8657a102482bd1d070cc322fc5c6007696a56f` |
| `target/tv-late-word-emitted/result.json` | `9a1171d47d2e8ef26c5c4978e206b826df7fef47793c4c41d03a83e103b712e5` |
| `target/tv-late-word-emitted/gas-observer-result.json` | `bda1371270f7fd6fb595706eb3a27f37ecfb37eed344127bf417a85c76ddb507` |

The 17 default checks bring coverage across saved audits to 2,088 of
2,228 capture IDs. The explicit paired results remain outside that count.

### Physical entry audit for terminal deduplication

The three-second census verifies 106 `terminal-dedup` regions. Four
module-entry proofs at 120 seconds per Lean invocation cover the remaining
18 regions. Each report's two raw IR hashes match the saved capture pair.
Both checked reachable graphs contain each credited block label. The entry
results join to the census by capture ID.

| Contract | Captured | Region proof | Entry proof | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 17 | 16 | 1 | 17 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 14 | 11 | 3 | 14 | 0 | 0 | 0 |
| Morpho Blue | 93 | 79 | 14 | 93 | 0 | 0 | 0 |
| Total | 124 | 106 | 18 | 124 | 0 | 0 | 0 |

A fresh serial `evaluate --all --require-verified --pass terminal-dedup
--timeout 120 --seed 0` run reproduces all 124 results through the normal
evaluator. It recaptures the same 2,228 IDs and reproduces the full census's
manifest, compiler and input fingerprints. Plain compilation and capture
compilation agree on the ABI, creation bytecode and runtime bytecode for all
three contracts, with the same output fingerprints as the full census.

The kernel starts at the imported physical entry with an empty stack. It
checks logical actions, continuation tags and reachable stack bounds along
the changed transfers into the shared blocks. Stateful requests and terminal
outcomes agree under shared preceding replies, position-independent handlers
and shared immutable slots. The compiler parser and constructor binding
remain trusted. Transfer costs, child behavior and forwarded gas remain
separate obligations. The live hook tries the entry proof for this pass in
unpriced mode. The evaluator uses it for regions without a local result.
The live compiler regression checks the shared-revert EVM IR fixture and
compares its ABI, creation bytecode and runtime bytecode with and without
validation.

Independent Rust replay assembles both saved Morpho `createMarket` pass
snapshots with later passes disabled. Both images bind the same two immutable
pushes to a fixed 32-byte fixture word. At 500,000 starting gas the calls
send identical calldata to an IRM that writes slot 7 and reverts with
`0xdeadbeef`. Replay reaches the failure branch at PC 9805 before the pass
and PC 9084 after it, each with 346,917 gas. The latter jumps to the shared
body at PC 174. Both images return the same revert bytes and leave the
original parent storage, empty child storage and no logs. The two images
end with 346,900 and 346,888 gas respectively.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent Rust replay | `857e527dae753105ba83cbf5e55d8632d5062699d3dbfecbc643d03879d24008` |
| Entry checker on Lean 4.34.1 | `bab058ba6f7a7ac6cc457d3fcc6be9203c8116177d955ea4fd692da97770ca2d` |
| Integrated checker on Lean 4.34.1 | `906ac4594d243a0921d0d59a27bf195190df76c444b73a0a7810a71e1bc54670` |
| `target/tv-terminal-dedup-entry/progress.json` | `b41ac79041aa8368d56231fe941644c62c9d5a4f707d766e38c3bd61f857774b` |
| `target/tv-terminal-dedup-final/results.json` | `e169bbec9f194a5f4f923be83a4025bf1a4ff0e2e7ed9e2907c88063298c94de` |
| `target/tv-terminal-dedup-replay/result.json` | `2ac4f573750459f71e645f760718d2cd0fc8f425381918f4d3dd0a56c57ae886` |

The join reaches 2,106 of 2,228 capture IDs across saved audits. The
three-second full census retains the counts recorded above.

### Pinned EVM stack rescheduling audit

The serial `evaluate --all --require-verified --pass stack-reschedule
--timeout 120 --seed 0` gate verifies all 17 captures. It reproduces all
2,228 capture IDs and the pinned manifest, compiler and input fingerprints.
Plain compilation and capture compilation reproduce the same ABI, creation
bytecode and runtime bytecode for all three cases.

| Contract | All heights | Fixed height | Source stack cap | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 1 | 3 | 1 | 5 | 0 | 0 | 0 |
| Morpho Blue | 5 | 4 | 3 | 12 | 0 | 0 | 0 |
| Total | 6 | 7 | 4 | 17 | 0 | 0 | 0 |

The stack schedule certificate keeps both sides' changed instruction
window from the independently exported block. It checks the matched prefix,
terminal and successor. The kernel compares every ordered stateful request
and its operands under arbitrary shared replies. A live continuation keeps
the entire outgoing stack. For a taken guard into a matched direct chain of
revert blocks, the proof interprets that chain, checks its temporary stack
slots and compares the two operands of `REVERT`. The revert then discards
the remaining private stack.

The sufficient-gas proof preserves original live exits and modeled reverts.
Original stack faults are unconstrained. A fixed compiler entry height and
the shared prefix's stack signatures can supply the admissible height at
the changed window. When a universal stack check fails, the prover can
derive a cap on source stack heights from the physical entry. The kernel
checks the cap on the exported continuation graph and uses the shared
prefix's stack effect to bind it to the window. It checks a source cap of
13 words for ERC20Mock and 30 words for the three Morpho retries. The parser,
opcode schema and mapping to the actual entering frame remain trusted. Any preceding
message effects and gas observations are supplied by the shared prefix
executor. Physical gas and child behavior require separate proofs.

The constructor window retains the normalized code reads from the independent
Rust exporter. Each assembly supplies byte positions for the recognized
argument and data copies. The checker compares the declared data and checks
the read operands in both assembled images. Independent replay executes the
saved Morpho constructor images with later passes disabled. At 1,000,000
starting gas, appending the same 32-byte owner argument yields the same
8,463-byte initialized runtime, owner storage word and event. The two frames
end with 974,731 gas. Omitting the argument yields an empty revert with no
logs on both sides, with 999,898 gas remaining.

The live regression checks both a direct revert and a chain through a shared
abort block, and compares ABI, creation bytecode and runtime bytecode with
and without validation. Redirecting the first guard to a different revert
body makes its schedule certificate fail. Independent Rust replay enters
the original, scheduled and redirected bodies with concrete stacks. The
original and scheduled versions both stop when the guard is untaken and
revert with empty data when it is taken. The redirected version reverts
with 36 zero bytes. The scheduled pair spends six and three fewer gas units
respectively on the untaken and taken paths in this fixture.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `8681de8e79a4afdb4f967f05a25f7c352ccdfc8ac30113e24301fe2e80c36a4f` |
| `target/tv-stack-reschedule-strict/results.json` | `bd6cafdaf567dce3fdf939e3d10ea72f70d5cded7987c9cc49ca9c47a35c5977` |
| `target/tv-stack-reschedule-pilot/constructor-replay.json` | `06fce2efa7e4e30861e71a6b11625788228f219d01975ef26d5365e3a3b24f0c` |
| `target/tv-stack-reschedule-pilot/guard-replay.json` | `851bcf9ac6e4c282a0714f83b8ea0991563a5a923cbd9fd25cf545a90a5d897a` |

The join reaches 2,123 of 2,228 capture IDs across saved audits.

The remaining IDs span 28 layer and pass pairs. The largest groups are
listed below. This join matches the corpus manifest and the contract input
and output fingerprints. It includes the complete physical-entry audits
and the MIR and EVM CFG retries.

| Layer and pass | Captured | Verified in saved audits | Open |
| --- | ---: | ---: | ---: |
| MIR `integer-cleanup` | 35 | 23 | 12 |
| MIR `dead-arg-elim` | 11 | 0 | 11 |
| MIR `jump-threading` | 52 | 42 | 10 |
| EVM IR `inline-returns` | 14 | 7 | 7 |
| MIR `memory-dse` | 10 | 3 | 7 |
| Other pass groups | 2,106 | 2,048 | 58 |
| Total | 2,228 | 2,123 | 105 |

The complete breakdown and individual IDs are in
`target/tv-integer-cleanup-current/remaining-by-pass.json`, SHA-256
`3b9ca221d2d25d25a757cd69b6ac3d86e0d42c6bc6c9c9ea80d5dc46d636f90f`.
All 11 `dead-arg-elim` IDs refer to a single Morpho capture pair. The
independently exported bodies agree across all 46 functions after removing
the unused decoder parameter and the constant argument at ten call sites,
with bijective SSA renumbering. This is the capture pair checked below.

### Strict MIR dead-argument audit

The serial `evaluate --all --require-verified --pass dead-arg-elim
--timeout 90 --seed 0` run verifies 11 of 11 captures, all in Morpho Blue.
It records zero unsupported, timed-out, inconclusive, failed or
counterexample results. The 11 capture IDs and their raw IR hashes match
the full audit. The source archives, inputs and normal and capture-enabled
ABI, creation bytecode and runtime bytecode match the pinned corpus.

The kernel checks the independently rendered typed action graphs for all
46 functions. Only declared internal argument slots may disappear. Each
retained read uses a live slot, and every direct or tail call projects its
operands in the original order. Induction on the activation and logical
work bounds composes the callees and preserves shared effects and returns.
Compiler/schema export, mapping typed operands and SSA identities to the
logical graphs, and shared effect and return handlers are premises. The
certificate covers unused parameter erasure. Physical gas, backend frame
placement, result pruning and arguments only forwarded into dead slots
remain separate obligations.

The regression compiles a real pass invocation that removes an unused
parameter from a helper reached by direct and tail calls. Changing a
retained argument fails the certificate. The direct Lean interpreter and
the pinned Rust replay independently observe the changed return. On the
archived Morpho pair, Rust also replays the decoder at the matched entry
with the original argument `4` and the empty projected argument list.
Both return pointer 128 and write the same five tuple words. Both revert
with empty data and no stores when an address word sets bit 160.

| Artifact | SHA-256 |
| --- | --- |
| Compiler executable | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial compiler launcher | `4e5a4f6faa73f5d017a534afaa4d3f9a8c052abe1c2435f192108577b79239e9` |
| Independent Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `10f7c3e02e78911133c555a666e6315b82ce219ffbbd1912e3bfaf5824d9b090` |
| `target/tv-dead-arguments-verified/results.json` | `58d4404ca37aa5422e5e6d2f32280af640331e5e4f8b18695b09b111ea39bf57` |
| `target/tv-integer-cleanup-current/dead-arg-export/decoder-replay.json` | `4bdbb2173b24814f0853af36b6b069b3d6e297d23900f5086d6944a3c416d44e` |
| `target/tv-dead-arguments-verified/remaining-by-pass.json` | `20900c1b65c8be548553f7bb79ed2cc6b1b4ed4d4a56a7c92ec40ec64a7477dd` |

The saved join reaches 2,134 of 2,228 capture IDs, with 94 open.

### Retrying MIR jump threading

The serial retry of the ten open `jump-threading` captures matches both raw
IR hashes for every saved ID. Four checks verify at a 20-second budget per
prover invocation. The kernel checks path agreement, matched reads and
writes and simultaneous phi assignments with shared logical handlers.
Six captures remain unsupported, bringing this pass to 46 of 52 verified.

The six remaining IDs share Morpho's `mircHmUK4` pair. The ordinary typed
CFG comparison reaches a source phi whose result is used only by its
following branch. The target branches on the selected incoming operand
or skips directly to the arm for a literal boolean. The remaining proof
needs to bind that predecessor-specific read and establish that the
eliminated phi result cannot be observed after the branch.

| Artifact | SHA-256 |
| --- | --- |
| `target/tv-jump-threading-current/results.json` | `1dbd03b39fff365833d59056bd85ee9276fc03f69b2f5452d4aa5733b477985c` |
| `target/tv-jump-threading-current/remaining-by-pass.json` | `dcf9603a109d9dcbb8177896a269f34474fadd1dbf85213b53f2274ccc29b6f8` |

That join reaches 2,138 of 2,228 capture IDs, with 90 open.

### Completed MIR jump-threading audit

The phi-guard certificate covers a block containing one `i1` phi, no
other instructions, and a branch that is the phi result's sole use. The
kernel checks the selected predecessor input against `State.enter` and
the ordinary typed branch read. The exported read inventory contains no
other read of the removed local. The proof checks that writing that local
cannot change any read in the inventory, and the typed CFG certificate
matches the resulting conditional or literal selection against the target.

These certificates preserve logical execution with shared state and
interaction handlers. The source exporter, read inventory and mapping to
the logical graph remain trusted. Physical gas and stack placement remain
open. The live MIR regression exercises a literal false input and a
runtime boolean input. Swapping the successors of the latter loses the
certificate, and the pinned Rust interpreter confirms a change from 21 to
22 for the same inputs.

The six previously unsupported Morpho captures all verify with a
25-second per-prover budget and the same before and after fingerprints.
Joining them to the 42 verified full-census checks and four earlier
retries covers **52 of 52** pinned `jump-threading` IDs. The join covers
13 Solady WETH, 15 OpenZeppelin ERC20Mock and 24 Morpho Blue checks. The
full-pass retry was stopped after the larger budget delayed already
covered captures. The final six checks were rerun from the frozen IR,
with the original compiler and independent replay executables preserved.

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `8e9c7d0337ba5ebf4ee7ab8231c7c4d67ac98b3a39c340c08e201c1522420f77` |
| `target/tv-phi-thread-final/results.json` | `c40eaa52a1e1371f61f06aae32ebce29a38cd0b6b8547eb3221be0c1b4946155` |
| `target/tv-phi-thread-final/jump-threading-complete.json` | `36ac67d903a1889d7225f63e99fe298b6031965cb81fe9cee4ab3aeeec4b17bf` |
| `target/tv-phi-thread-final/remaining-by-pass.json` | `bb199a14e32872f8be65b1826ea496f6578997b8d9a328d361da79bbdbc183e8` |

The saved corpus join reaches 2,144 of 2,228 capture IDs, with 84 open.

### Completed physical-entry audit for return inlining

The live hook tries physical entry for unpriced `inline-returns`. The
evaluator reuses a module proof for an unresolved capture when that proof
visits the captured block label in both snapshots.

Serial retries at 90 seconds per stage verify the open WETH and ERC20Mock
captures. The checker matches copied terminal bodies and resolves stack-carried
returns from physical entry. Both raw input fingerprints match the pinned
capture records. A live EVM IR regression compiles a copied revert with and
without validation. The ABI and creation and runtime bytecode are identical.
The kernel checks logical effects and transfer admission, with physical gas
and the opcode-handler correspondence outside this proof. The pinned Rust
tool supplies the source graphs used for the retries.

The initial entry check for the five open Morpho captures rejected a changed
action. The captures share a module pair with a return tail whose inlining
cancels two `SWAP1` operations across a static jump. The checker now checks
the two swaps on the imported graph, proves a minimum height of two from
physical entry, and keeps the original transfer's temporary stack demand.
The pure stack actions restore every word before the return. Other paths
into the shared tail keep its swap. On focused fixtures the checker accepts
the original rewrite, rejects a changed return value, and rejects a path
with one word at the first swap. Independent Rust replay observes the
changed return value and the exception on the short stack.

The pinned Rust replay also reaches the affected Morpho Blue return in
both assembled `withdrawCollateral` paths. The runtime images fill the
same immutable word at the original width. Both calls resume with the
same stack, debit one unit from the recorded collateral position, and leave
identical storage and logs. The token stub returns true. The rewrite consumes
30 less gas on this fixture.

The serial check at 120 seconds per stage compares 14,481 logical actions
in the Morpho module. The three canceled pairs have checked lower stack
bounds of 8, 10, and 10. The entry proof reaches all five captured block
labels in both snapshots and both raw fingerprints match for each capture.
The join covers **14 of 14** pinned `inline-returns` capture IDs. It includes
one Solady WETH, six OpenZeppelin ERC20Mock, and seven Morpho Blue checks.
The saved corpus join reaches **2,151 of 2,228**, with 77 open IDs.

| Artifact | SHA-256 |
| --- | --- |
| `target/tv-inline-returns-entry/results.json` | `06f09eab96fe3e78b52a607f14e7ff443fdd8d1a64efc390c5c8934454667be9` |
| `target/tv-inline-returns-entry/remaining-by-pass.json` | `4819f627438fc447e2f65ec2e9b851202d706e6979ce9a25d91d2fe4f4d93d9d` |
| `target/tv-inline-returns-entry/morpho-withdraw-replay.json` | `494963dd43a3e8f19e76d845a885aa82e0902479bc466d37771f16021c312e40` |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Serial launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `5053dee97569b4ba53ffe2f577798c0a8bbf609cf10e377402186462d63171af` |
| `target/tv-inline-returns-entry/morpho-verified.json` | `09729dcb1aa36ff562b30f4eabf638f2152b13f99aeea9713a2962b791e8763b` |
| `target/tv-inline-returns-entry/inline-returns-complete.json` | `e848c435e997132ea410c420f750f738153634f38594ec4e6d55de47faefc7d2` |
| `target/tv-inline-returns-entry/remaining-after-morpho.json` | `69636f6feb72c87d19363bca4d288d2b2715f9d07034e89bc6b05456615ab49c` |

### MIR redundant and terminal word stores

The state-reuse certificate now checks a repeated `mstore` whose dominating
store publishes the same typed address and word. The checked slice excludes
redefinitions of either operand. The producer activates all 32 bytes, and
the intervening actions must preserve those bytes on every continuing path.
The model's successful store is then an exact frame identity. Callee paths
that revert still execute their original writes and revert data.

For a store suffix immediately before `STOP`, the kernel checks the literal
address ranges within 64 KiB. The stores can expand private memory. The
terminal observation retains the earlier effects and discards that memory.
The comparison retains GAS and message requests with shared replies. The
source exporter and action binding remain trusted. These certificates use
logical, unpriced MIR execution.

Serial checks at 60 seconds per stage verify Solady WETH `permit` after
dropping its last two stores and Morpho Blue `_isHealthy.31` after removing
a repeated scratch store across a returning arithmetic helper. Both raw
before and after fingerprints match the frozen corpus. The regressions
use Lean and the Rust interpreter to distinguish a write that changes a
live word and a write whose bytes reach a log before `STOP`.

The saved join covers **5 of 10** pinned `memory-dse` checks and
**2,153 of 2,228** corpus captures, with 75 open. The remaining `memory-dse`
captures change live heap cursor traffic in helpers and their callers or
remove a cursor write before a loop that returns data.

Pinned Rust replay agrees on the result and live state of `_isHealthy.31`
for an explicit market fixture. It also confirms the returned array in one
`extSloads` fixture. The `load_storage_bytes` replay returns address 128 on
both sides, with final cursor 160 before and 128 after. Its proof needs a
caller whose behavior is independent of that update. Both transfer helpers agree
at initial cursor 128 with a shared GAS sample and an empty-return child.
At initial cursor zero, the original helpers finish with cursor 32 and the
rewritten helpers finish with cursors 160 and 192. The remaining proof needs
to establish the initialized caller heap. The `liquidate` proof also depends
on `safeTransferFrom` because the selected capture changes both bodies.

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `a55ed55bbeda5f7a9bcefe8a44757ea6cb4db792367145f0f41747e56b510ede` |
| `target/tv-memory-dse-current/memory-store-certificates.json` | `731f0a37a222b57fc49de9c84dd3b752484cbe8ef8e89ee1c4a471c5c7e46d57` |
| `target/tv-memory-dse-current/remaining-after-stores.json` | `194067eec29daf047e2da0557f003b9120dba6d1aff9e76156a9add16bd5cb2f` |
| `target/tv-memory-dse-current/rust-mir-replay.json` | `5f19307195f18f10708684525545460a897162407c1a885a09d8df138d76ac93` |
| `target/tv-memory-dse-current/raw-heap-replay.json` | `e7db9cdf8b29bcf93e3894692b9d001781f27bed0186a215743fde35e6516957` |

### Lowered heap cursor in the transfer helpers

With `--valid-heap`, the checker now verifies the frozen `safeTransfer` and
`safeTransferFrom` `memory-dse` captures through their direct callees. The
rewritten body substitutes the cursor published by `MSTORE(64, old + delta)`
for the later `MLOAD(64)`. The raw load reads the active word without growing
memory. The raw store publishes the exact 256-bit value. The checked-allocation
contract supplies the initial heap cursor. Raw cursor writes use a separate
invariant for the published word and active memory, with the initial floor
used to check disjoint addresses. Returning raw CALLs retain the active
word when the output interval is empty or disjoint.

The certificates assume an initialized logical caller heap, defined typed
inputs, and shared GAS and message replies. The source exporter binds
the raw operand expressions and checked cursor edges. The default corpus
count remains **2,153 of 2,228** while the ABI-to-helper heap obligation is
open. The focused regression independently replays equal initialized
executions, a zero initial cursor that aliases a payload write, and a
CALL that writes its output at byte 64. The latter loses the certificate
and yields 42 before reuse versus 256 after it.

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `97c263c1a94de1a4d50be84e39597010bd64b76f723920a1175d89c3c77d81a7` |
| `target/tv-memory-dse-current/conditional-transfers.json` | `0a7b16cdba285ad957881e753e807b33131044014a32217454e04aa4510ae4f6` |

### Metered heap producers for the Morpho transfer callers

The typed capture's runtime dispatch and transitive direct calls identify
eight public entries that can reach a changed transfer helper. The entry
checker now retains a symbolic ABI word until an emitted unsigned-width
guard consumes it. The kernel derives a zero guard result from the supplied
word bound. The other emitted actions include the selector and length
checks, each static branch, and the `MSTORE` to byte 64.

| Public route | Selector | Minimum bytes | Address offsets | Cut PC | Cursor | Instructions | Gas |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: |
| `repay` | `0x20b76e81` | 292 | 228 | 1442 | 288 | 57 | 222 |
| `supplyCollateral` | `0x238d6579` | 260 | 196 | 1442 | 288 | 62 | 244 |
| `borrow` | `0x50d8cd4b` | 292 | 228, 260 | 1442 | 288 | 61 | 236 |
| `withdraw` | `0x5c2bea49` | 292 | 228, 260 | 1442 | 288 | 71 | 280 |
| `withdrawCollateral` | `0x8720316d` | 260 | 196, 228 | 1442 | 288 | 66 | 258 |
| `supply` | `0xa99aad89` | 292 | 228 | 1442 | 288 | 45 | 176 |
| `liquidate` | `0xd8eabcb8` | 292 | 164 | 1442 | 288 | 55 | 220 |
| `flashLoan` | `0xe0232b42` | 100 | — | 6303 | 128 | 45 | 188 |

The proofs quantify a matching selector, zero call value, the listed length
and 160-bit address bounds, and arbitrary initial journal. They establish
the heap contract at the cut and prove rollback for every insufficient gas
balance. The pinned Rust executor reaches each cut with zero gas at the
exact charge and exhausts gas one unit below. An independent regression
changes the address test from shift 160 to shift 159. The changed image
loses its entry certificate and raises an exception for an address with
bit 159 set, which reaches the original heap store.

For the seven routes sharing PC 1442, the kernel composes the heap prefix
with the emitted market decoder. The decoder takes 49 instructions and 198
gas. Under the four canonical market address bounds, its stack carries the
pointer 128 into each route's own continuation. Its nine memory words are
`[0, 0, 288, 0, w0, w1, w2, w3, w4]`, and the cursor still satisfies the
initialized heap contract. Rust replay reaches the same return PCs with
nonzero canonical market words and checks the combined budget at and one
below the exact charge.

| Public route | Decoder return PC | Gas from ABI entry |
| --- | ---: | ---: |
| `repay` | 4229 | 420 |
| `supplyCollateral` | 4669 | 442 |
| `borrow` | 3680 | 434 |
| `withdraw` | 3183 | 478 |
| `withdrawCollateral` | 4943 | 456 |
| `supply` | 2494 | 374 |
| `liquidate` | 5220 | 418 |

The seven market routes still need the path from each decoder return to
the relevant transfer helper and a binding to its MIR activation.
Separately, direct typed MIR execution and pinned Rust replay agree on the
`extSloads` return for an explicit two-slot world.

| Artifact | SHA-256 |
| --- | --- |
| Pinned runtime bytecode | `d2c1c3d7bb22df8c2e0e9853f10f2657af1c547028e7287b0452a9943a23cd2e` |
| Checker on Lean 4.34.1 | `908bea3671518be7b5ee7aa273c4191fefde35d618da5867ffe5b62f2f4c3c2c` |
| `target/tv-memory-dse-current/heap-prefix-caller-audit.json` | `3f828471ff150a9dd14bedba50ba881ee3f151ae46b242acea64d3db724a11b6` |
| `target/tv-memory-dse-current/shared-decoder-kernel.json` | `bb8e1bd2293a442f184aba5b100302a0cf8eb6de678b13a806effd39d1c15dba` |
| `target/tv-memory-dse-current/shared-decoder-rust.json` | `5fef4fc3913cc0e0b114d4fc1437d443625e69de03769def63a0dda66f9dfd97` |
| `target/tv-memory-dse-current/extSloads-world-proof.json` | `29523962304188265e7a0ac83d9059b62100ef076e21ecb4b5a5d18f2a04088d` |

### FlashLoan entry to the first transfer helper

Lean composes the 188-gas heap prologue, the 152-gas decoder suffix, and
the amount guard, scratch write, event log and internal jump. The metered
prefix starts at PC zero and reaches `safeTransfer` at PC 3540 after
111 instructions and 2,164 gas. Its stack starts with continuation PC
6396, token, caller and amount. The first three memory words contain the
amount, zero and the free-memory cursor 128. The joint theorem starts both
typed MIR helper captures with these arguments, the initialized cursor and
the journal after the log. It also checks the bytecode prefix's rollback
for every smaller gas budget.

The entry proof assumes Cancun, a writable zero-value call, selector
`0xe0232b42`, a word-representable calldata length of at least 132 bytes,
a canonical dynamic offset of 96, a bounded bytes slice, a clean 160-bit
token address and a nonzero amount. It quantifies the initial journal and
remaining gas. The checked theorems depend on `propext`, `Classical.choice`
and `Quot.sound`.

Pinned Rust replay independently reaches the same entry at the exact
charge and rolls back the log one gas below. It checks the token address
and 68-byte `transfer(address,uint256)` payload at CALL PC 3599. Changing
`DUP3` to `DUP2` at PC 6388 changes the helper's token argument from 13107
to 1 in the fixture, and Lean rejects the original proof at that byte.

The proof boundary is the first helper's entry. Relating its MIR body to
the emitted helper, resuming through the callback and second transfer,
and departing from the canonical offset still require proofs. The saved
corpus join stays at 2,153 of 2,228, including 5 of 10 `memory-dse` checks.

From the repository root, the retained audit script regenerates both Lean
sources and reruns the kernel and Rust checks serially.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  target/tv-memory-dse-current/check-flash-heap.py
```

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `9b8edb186d08da58466ac57cc1d489e734bd190a054059e7864ac5cb25d53793` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| `target/tv-memory-dse-current/FlashLoanTransferEntry.lean` | `843442a5cfae697a5c21ceaf3e735253a1fe8aa60986ff8364b8a4179c3d1790` |
| `target/tv-memory-dse-current/FlashLoanTransferEntryWrongArg.lean` | `1fc82920c673eed253a34b554d0e5deb1a9baeb143a768a57f6ac56a7b5620bd` |
| `target/tv-memory-dse-current/flash-first-helper.json` | `196bcf0e1a2c11048a2e1b81bf4000b042c12e51b1f3b1483c0370e6e30a4634` |

### FlashLoan first token call and child return

The kernel extends the entry proof to GAS at PC 3598, CALL at PC 3599,
and the resumed caller at PC 3600. It checks the code-size probe and
warming, the five memory stores, and the complete 68-byte payload
`transfer(caller, amount)` at byte 160. The caller's active memory is
256 bytes and its free-memory cursor is 256. CALL uses zero value and an
empty output interval. On return the caller retains its exact memory and
receives the child's success flag, returndata and journal from the ordinary
EVM interpreter.

The theorem inherits the canonical Cancun FlashLoan entry conditions
above. It assumes the token passes the code-size guard, depth is below
1,024 for the paid call, and the paid root gas fits a word. It quantifies
the token's actual code, the initial journal, and the available gas and
work. The 155 instructions before GAS cost 2,310 plus the code-size probe
fee. GAS deducts two, and CALL deducts 100 before applying EIP-150. If
`available` is the gas left after those deductions, the child receives
`available - available / 64`. The parent resumes with `available / 64`
plus the unused child gas. The composed theorem executes the actual child
and resumes ordinary execution with its effects and remaining work. A
separate theorem checks root rollback below the CALL payment threshold,
including all budgets that exhaust at the prefix, GAS or CALL. Lean's
axiom audit lists only `propext`, `Classical.choice` and `Quot.sound`.

Pinned Rust replay uses a token that returns its GAS word, then repeats
with a token that reverts with the same bytes. It checks the call operands,
unmodified parent memory, child flag and returndata, and exact gas at
PC 3600. The one-unit-short run exhausts gas and discards the FlashLoan
log. The exact minimum pays for CALL and returns a failed child to the
caller with zero remaining gas. Changing GAS to PC at 3598 reduces the
cold fixture's forwarded gas to 3,598 and fails the kernel's byte check.

| Token access, with 500,000 root gas | Minimum to pay CALL | GAS sample | Child gas | Parent gas at PC 3600 |
| --- | ---: | ---: | ---: | ---: |
| Cold | 5,012 | 495,088 | 487,254 | 494,973 |
| Warm | 2,512 | 497,588 | 489,715 | 497,473 |

This theorem reaches the first external child return in the pinned
runtime. The next section checks the emitted helper's continuation.

From the repository root, rerun the retained entry audit above first if
its generated source is missing. The call audit then checks the original
and changed Lean sources and runs the pinned Rust replay serially.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  target/tv-memory-dse-current/check-flash-call.py
```

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `ec1cac12d516f957df3b5b45ebf80212cae9ce82a79305a8e1d4ca94f3bcb0e9` |
| `target/tv-memory-dse-current/check-flash-call.py` | `770d646a8bc17cf2f162f4d6c29c42de9686c0aa5e8ba826a8c0cc6f7fecd596` |
| `target/tv-memory-dse-current/FlashLoanTransferCall.lean` | `1eb4329c6e9a9e7827471621438ae91cee113f5bb52c8af3116827e427f93ef9` |
| `target/tv-memory-dse-current/FlashLoanTransferWrongGas.lean` | `2004e1f712efa5ec88ba624e917aadcaf72d4f20104a920d24ffc449abee6d81` |
| `target/tv-memory-dse-current/flash-first-call.json` | `1780bc321e5de4c299d8c70dd99260ea9864437c2f4d5db2dc12f3f261b1d0c1` |

### FlashLoan first transfer's returndata continuation

The continuation uses the actual `flashResume` frame from the first CALL
certificate. The kernel checks the emitted cursor update, length header,
copy, boolean decoder, and each jump or revert. Successful paths resume
the FlashLoan caller at PC 6396 with its saved stack and child journal.
Failure paths return the decoded helper error or empty revert data. The
ordinary root executor restores the initial journal on either revert or
exhaustion. Each path checks all insufficient gas balances separately.

The path proofs assume the checked Cancun FlashLoan entry, returned child
flag and branch conditions, and a buffer of at most 65,248 bytes. The copy
starts at byte 288, so this fits the model's 64 KiB arena. For
`words = (length + 31) / 32`, each path pays its fixed cost below plus 3
for the header expansion, `3 * words` for the copy and the difference
between memory prices at `9 + words` and `9` words. The kernel checks
bytes and immediate operands against the pinned emitted runtime.

| Child return | Fixed gas | Physical result |
| --- | ---: | --- |
| Success with empty data | 107 | Resume FlashLoan |
| Success with true | 205 | Resume FlashLoan |
| Success with false | 262 | Revert with `transfer returned false` |
| Success with a noncanonical bool | 162 | Empty revert |
| Success with a short nonempty buffer | 134 | Empty revert |
| Child failure | 149 | Revert with `transfer reverted` |

Pinned Rust replay uses the unchanged runtime from PC zero. It checks
each helper exit, the exact gas cutoff with a nonwriting token and the
out-of-gas result one unit below. A successful token write commits and
both the false result and token revert discard the writes and root log.
The maximal 65,248-byte true result consumes 20,634 gas in the tail and
fills the active 65,536-byte arena. Raising the bool guard literal at
byte 8120 from 1 to 2 makes the original malformed fixture reach PC 6396
in Rust. Lean rejects the changed immediate. Each successful path
certificate lists only `propext`, `Classical.choice` and `Quot.sound`.

The audit reuses the retained first-CALL source and receipt. The proof
driver is `solar-tv/tools/check_flash_return.py`. Its generated Lean
sources and Rust observations are retained under `target/tv-memory-dse-current/`.

```sh
flash_audit=target/tv-memory-dse-current
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_flash_return.py \
  --baseline target/tv-full-post-guard-walk/morpho-blue/baseline.json \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue/world.json \
  --compiler target/tv-pinned-corpus.wa91PI/tv-serial-solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --prior-proof "$flash_audit/FlashLoanTransferCall.lean" \
  --prior-receipt "$flash_audit/flash-first-call.json" --output "$flash_audit"
```

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `56f23fbe7adb97878333127338c3bc7ca086c5ab6486204f6c82e25135fabfb5` |
| `solar-tv/tools/check_flash_return.py` | `f8eb759b571c62b4f3e8db7318438f8fd1ace660f14f78a91949fd03f3012afa` |
| `target/tv-memory-dse-current/FlashLoanTransferReturn.json` | `98c0ac3dba23b82c5531e874907e482b05c3668ed0834cf6746459886da148d9` |

### Complete FlashLoan callback and repayment fixtures

Three explicit Cancun worlds execute the pinned bytes from PC zero to
the public exit. The checker uses 253 kernel-checked trace segments and
links them back to the ordinary bytecode step function. The end theorems
compare status, returndata, gas, both accounts' slot zero and the exact
committed logs. The checked theorems use `propext` and `Quot.sound`.

The successful callback receives the three-byte payload `deadbe` at
CALL PC 6477. Repayment calls the token at PC 3111 and sends
`transferFrom(caller, Morpho, 1)`. Independent Rust probes check the
actual destinations, full encoded inputs and zero value and output size.
In the two failure fixtures a callback reverts after a write, or the
second token call returns false after a successful first transfer and
callback. Both executions discard the accumulated writes and log.

| Fixture | Public exit | Gas remaining | Callback slot | Token slot | Logs |
| --- | --- | ---: | ---: | ---: | ---: |
| Successful callback and repayment | Empty success | 449,654 | 119 | 42 | 1 |
| Callback reverts | `deadbeef` | 450,213 | 0 | 0 | 0 |
| Repayment returns false | `transferFrom returned false` | 449,529 | 0 | 0 | 0 |

Run the complete fixtures after the returndata audit has checked the
first-CALL module and written its receipt.

```sh
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_flash_complete.py \
  --baseline target/tv-full-post-guard-walk/morpho-blue/baseline.json \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue/world.json \
  --compiler target/tv-pinned-corpus.wa91PI/tv-serial-solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-memory-dse-current
```

| Artifact | SHA-256 |
| --- | --- |
| `solar-tv/tools/check_flash_complete.py` | `a85d2c390e023e9e958ed482722c21d40d7f32bcccd1ae262fce2a85d85fa316` |
| `target/tv-memory-dse-current/flash-complete-replay.json` | `4e9dda6420f8211924c572b089a7aebe5fffb075f6a2e75a77cf991d23e0272e` |

### FlashLoan correspondence with both MIR captures

The FlashLoan `memory-dse` before and after captures now have a checked
connection from their typed runtime entry to the emitted bytecode's
public exit. The certificate compares status, returndata, committed
accounts and logs in all three worlds above. The link uses 237 checked
MIR trace segments and the 253 bytecode segments. Lean checks that the
imported image matches the pinned runtime bytes, and that the relevant
typed instructions in both captures are at the declared CALL sites.

`MIR.CallHandoff.agrees` covers both the callback at PC 6477 and the
repayment CALL at PC 3111. Given a related operand stack and SSA reads,
staged equal input slices, matching parent context and journal, and
Cancun parent depth below 1,024, the equation compares the physical CALL
with the MIR external operation. It carries warm and cold access cost,
unpaid access, EIP-150 forwarding, and the actual child's flag, work,
returndata, journal and returned gas. It admits distinct private memory
outside the input slice. The requested gas must fit MIR's 30-million cap.

`MIR.FlashCallback.stagedBytes` proves the callback ABI payload for any
payload and amount whose padded buffer fits active memory. Its proof
includes the zeroing store, so the original padding bytes can be dirty.
`MIR.TransferFromFrame.projectedInput` supplies the canonical
`transferFrom` payload under the existing active-arena and heap bounds.
The CALL certificates use the modeled Cancun child interpreter with
available bytecode and admit failure and changes to state. The checked symbolic
certificates use `propext`, `Classical.choice` and `Quot.sound`.

Independent Rust replay parses both original MIR captures and runs each
from its runtime entry. The replay matches the physical observations
above and independently checks remaining gas at each child return.
The six additional payload lengths 0, 1, 31, 32, 33 and 65 use a callback
that writes the hash of its calldata. Replay compares that write across
both captures and the emitted runtime, and checks the full callback and
repayment payloads at the physical CALL sites.

| Fixture | First transfer return | Callback return | Repayment return |
| --- | ---: | ---: | ---: |
| Successful callback and repayment | 472,883 | 450,257 | 449,767 |
| Callback reverts | 472,883 | 450,246 | — |
| Repayment returns false | 472,852 | 450,232 | 449,799 |

The full-entry MIR traces use the physical GAS samples and message
budgets. Symbolically deriving those samples and the entire callback and
repayment continuation from arbitrary ABI input, including each memory
expansion and whole-frame gas, remains open. The saved corpus join stays
at 2,153 of 2,228.

After the complete-fixture check, run the MIR and CALL-site certificate
with the original capture pair.

```sh
capture=target/tv-full-post-guard-walk/morpho-blue/captures/mir37PqO9
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_flash_mir.py \
  --before "$capture/before.mir" --after "$capture/after.mir" \
  --baseline target/tv-full-post-guard-walk/morpho-blue/baseline.json \
  --world target/tv-integer-cleanup-bytecode-probe/morpho-blue/world.json \
  --compiler target/tv-pinned-corpus.wa91PI/tv-serial-solar \
  --replay target/tv-pinned-corpus.wa91PI/solar-tv-replay \
  --output target/tv-memory-dse-current
```

| Artifact | SHA-256 |
| --- | --- |
| Emitted runtime | `d2c1c3d7bb22df8c2e0e9853f10f2657af1c547028e7287b0452a9943a23cd2e` |
| Original `before.mir` | `7781ca15dbaadcaa6a3a0b22ea47f6f93583c9a7354aa5f34fbc6be04ab7efe1` |
| Original `after.mir` | `29956cf52d45c9a1d6603c6a95325fde8e4a29f57259ffe8eb785abe3cbf96aa` |
| Pinned compiler | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Fixture world | `8851789b4be780ec480d67d0b3a95800d0de23f7bcfbbc5d0af25acad938ec2d` |
| Checker semantics on Lean 4.34.1 | `7bfb6cdbe165b4b4073b7e616e807beeecee2a4b95a37214a5202995b0ac8394` |
| `solar-tv/tools/check_flash_mir.py` | `07f5d2c13e50affe86d93176ed4e6d781f2f57481e4c3126bfb42362732271b2` |
| `target/tv-memory-dse-current/flash-mir-correspondence.json` | `0cc1d208b49995a0976d57b076d98704475202541df1f3dd840537f4a174aa6e` |

### Frozen corpus retries after the return proofs

The serial 60-second retries close six of the ten previously timed-out
captures. Lean checks the rooted function tables for two WETH
`function-dce` captures, a terminal-pop deletion and an effect-prefix
rewrite in Morpho EVM IR, and the resolved phase rewrite and typed
jump-chain for Morpho's `lower-evm-shaped` and `place-reads`. The
other four checks return unsupported at that budget.

The maximum-word guard normalization closes ERC20Mock's
`word-sequence` capture for `transferFrom`. The proof equates an
unsigned comparison below the maximum word with inequality against that
word, including the emitted form that tests whether the bitwise
complement is nonzero. The typed graph comparison retains storage
effects and the reachable helpers under shared logical handlers. A
regression changes the bound by one. That pair loses the proof, and
independent Rust replay takes the other branch at the separating input.

The 90-second whole-entry `loop-layout` proof visits the two pending
ERC20Mock labels on each side. It checks logical actions, control flow
and physical-entry stack admission. Physical transfer pricing stays
outside the certificate.

The 90-second whole-entry `tail-merge` run visits all three pending
Morpho labels on both sides. The stack-schedule check verifies all five
pending `stack-normalize` captures at 25 seconds per stage, preserving
ordered interactions and the live stack under shared handlers.

The frozen Morpho `extSloads` SCCP capture now verifies through the
ordinary MIR checker. Scalar folding exposes a literal inactive check.
The typed projection uses `MIR.ScalarChecks.inactive` and checks 27
matched points with 97 live-local pairs. The regression replays both
unchanged loop results and the panic when the guard is changed to true.

The frozen `extSloads` `simplify-phis` capture now verifies through the
same checker. It projects three self-carried values to single seeds.
Lean checks dominance for each self edge and the typed read of the
preserved value. This uses the existing SSA binding for the seed and
phi definitions. Independent Rust replay agrees on the seed value and
shows a different result when the backedge replaces it.

The saved join reaches **2,172 of 2,228**, with 56 unsupported captures.
It adds 19 verified IDs, two for WETH, three for ERC20Mock and 14 for
Morpho Blue. Each result matches both raw capture hashes for the original
ID. The time budgets and checked scopes vary across the retries.

Three larger `reorder-pushes` stack-schedule retries did not close at 90
seconds per stage. Nine cyclic MIR retries still have mismatched typed
actions without an applicable state-read proof. The remaining cases
include 12 `integer-cleanup`, six EVM `outline` and five MIR `memory-dse`
captures. The original reports for 24 remaining MIR captures stop at
`GAS`. The exact-gas witnesses for `permit` and `flashLoan` still apply.
Those outcomes require a gas-refinement argument under the selected call
policy.

The retries use the pinned compiler launcher
`c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165`
and Rust replay
`1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c`.

| Artifact under `target/tv-close-coverage/` | SHA-256 |
| --- | --- |
| `timeouts.json` | `9521f21693004a1070a6a2af89919a49deb54bb84078b0041f2c70ec54b6ac19` |
| `nonmax-report.json` | `fd7dc0b559e056261e59c96de8924104140264555b0a82f1078b29b595a70405` |
| `loop-layout-results.json` | `7b84586ffe8991d1bc8565921297404990b86147fadb59543abfd1d37041369c` |
| `tail-and-schedule-results.json` | `a8a4674835828f193f16ae30a67ef85fde12b01686fe700fbacf18806d38b48c` |
| `cyclic-results.json` | `808d7e10905aa6d47cd2541f6afb36fe964f448118ad0bef05d49515d6f6026d` |
| `phi-results.json` | `d8dc32069b6592354b82c1e32737bd8b206f02a4626ea18aeae0e42b26e08266` |
| `remaining.json` | `6927ec11f0312910fa21a81b4e52a72b85b8ce680357235172d107c332b5044d` |

### GAS-blocked MIR retries

The 24 captures whose original diagnostic stopped at `GAS` were
retried serially with `--interaction-trace` at 18 seconds per proof
stage. These proofs quantify over typed arguments and shared replies.

| Pass | Verified with shared replies | Unsupported | Timed out |
| --- | ---: | ---: | ---: |
| `check-elim` | 0 | 1 | 0 |
| `cse` | 0 | 3 | 0 |
| `integer-cleanup` | 3 | 3 | 6 |
| `memory-dse` | 0 | 3 | 0 |
| `sccp` | 1 | 0 | 0 |
| `word-sequence` | 0 | 3 | 1 |
| Total | 4 | 13 | 7 |

The four shared-reply proofs cover both WETH `permit` captures, Morpho
`flashLoan`, and Morpho `setAuthorizationWithSig`. The separate
physical certificates for `permit` and `flashLoan` use the explicit
call rules and selected budgets above. These scopes leave the ordinary
saved count open for those IDs.

The ordinary MIR checker now verifies Morpho `safeTransfer` and
`safeTransferFrom` in `word-sequence`. The CFG certificate recognizes
the two forms of the rounded allocation size when the intermediate
SSA values are private. Lean proves the equality modulo 2^256 and
checks the live allocation operands, guards and ordered `GAS` and
message requests. Rust independently confirms that using 62 in place
of 63 changes the result when the length is one. The proof retains
shared effects and leaves final bytecode pricing open.

The saved join reaches **2,174 of 2,228** with 54 open. Both new
results match the original capture ID and before/after IR hashes.
Twenty-two of the original GAS-blocked records remain open in the
ordinary audit.

| Artifact in `target/tv-gas-refinement/` | SHA-256 |
| --- | --- |
| `gas-interactions.json` | `06ebc15c3705c07467d7aa2669e15baf176c2d969a9c3f0b5721a7931921dd03` |
| `rounded-results.json` | `17cdae482711020fd1bcf22835dec85071e30cbde5768dacc33ce596c15132ce` |
| `remaining.json` | `32bfe902de2208c22697003e061bb3a16ec53c7519f9c8441989c5f399f36861` |

### Outlined Morpho prefix and continuation

The ordinary EVM region checker verifies the six previously open Morpho
`outline` captures for `bb119`, `bb146`, `bb174`, `bb207`, `bb235` and
`bb275`. All six select sites in the same frozen before/after pair. An
independent Rust IR export binds each call to helper `bb491`, its unique
return label and the original branch to `bb90`. The kernel checks the
source-entry bound over 15,164 provenance states and 173 resolved
returns. The maximum source height is 30 and the proposed cut bound is
32. The local certificate checks the exact return-stack permutation,
the original live guard stack, and the ordered memory and storage
requests for all shared replies.

The certificate assumes sufficient gas, a shared context for the
unchanged code and abstract label correspondence. Physical relocation
and the price of the extra transfers remain open. An assembled
regression uses both outcomes of the guard. Independent Rust replay
agrees on both outputs and detects a changed return rotation.

The saved join reaches **2,180 of 2,228** with 48 open. Each closed
capture matches the report's checked label set and both original
capture hashes. This joins checked retries to the frozen audit.

| Artifact in `target/tv-gas-outline/` | SHA-256 |
| --- | --- |
| `outline.json` | `9b4b04726966c9f35cbbff29984ce7015d8240a1c39242249f5ede5699ee41f0` |
| `remaining.json` | `3895297a8faa55a5a0d9e2d63af48240279ca05ade468beb6a3202947f82c392` |

### Morpho PUSH schedules and a redundant MIR check

For three `reorder-pushes` captures, the stack schedule proof now
simplifies the unpriced interaction tree directly. Lean proves that
this tree is the projection of the original priced effect tree. At
each cut the simplifier uses the kernel-checked entry stack bound,
including the initial height before any new word is pushed. The
proof checks the live stack, the arguments to `KECCAK256` and
`SLOAD` where present, and all shared replies. The compiler hook
and corpus runner try this route for `reorder-pushes`.

The three positive reports cover `bb491`, `bb94` and `bb414`.
The two remaining captures encounter unmodeled relocation or an
opaque code or call continuation. The certificates assume sufficient
funding and shared execution of the surrounding code.

The `check-elim` capture of Morpho `mulDivUp` now closes as a
compositional effect tree. On the path to the erased division guard,
the first comparison already established a nonzero denominator.
The kernel checks the result and the ordered revert writes for all
input words and shared replies. Rust replay of the original MIR on
both sides returns 9 for `(6, 7, 5)` and Panic(17) in the three
fixtures for zero denominator, multiplication overflow and addition
overflow.

The saved join reaches **2,184 of 2,228**, with 44 open. The largest
remaining groups are MIR `integer-cleanup` (12), EVM `block-cse` (5),
MIR `memory-dse` (5), MIR `check-elim` (4) and MIR `cse` (3).
Two of the five `reorder-pushes` captures remain open. The 22 outstanding GAS-blocked
MIR IDs remain part of this total.

| Artifact in `target/tv-gas-outline/` | SHA-256 |
| --- | --- |
| `reorder-fixed/morpho-blue-bb491.json` | `0368787167b32aa4f5970a4efb47910b1ddc7aa5f39760f153f1d11f195e82ad` |
| `reorder-fixed/morpho-blue-bb94.json` | `d6acc9fe2005c4d62775b5f367932ebfee6c402aadaeca9f79d12c76e168d1cc` |
| `reorder-fixed/morpho-blue-bb414.json` | `6c62cb30b099f0e07622ac065e59a6681b3fde4603d884c8b6aae86aeb4ff64d` |
| `mul-div-up.json` | `435d36597f10d8b99a227b4ec73a740d38ed3ee3d49c60104447a8f1cb1de180` |
| `mul-div-up-rust.json` | `30e1d222e92d7dcd39991499a038cf00756e79f513dd699c5fa9c1d8ec10e1d8` |
| `remaining-after-guards.json` | `2842fb4bdcc22478c846c91cd90ab7a40d815dca233b85a45b4ad12c1f535f1c` |

### Return-label schedules and bounded MIR guards

Six serial retries verify against the original capture pairs. The join
matches the capture ID, checked function or block, and both raw IR hashes
for each retry. The saved total is **2,190 of 2,228 (98.3%)**, with 38
unsupported checks and zero remaining timeouts or failures in the join.

| Layer and pass | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| MIR `integer-cleanup` | 23 | 12 | 0 | 0 |
| EVM IR `block-cse` | 8 | 2 | 0 | 0 |
| MIR `memory-dse` | 5 | 5 | 0 | 0 |
| MIR `check-elim` | 5 | 2 | 0 | 0 |
| EVM IR `reorder-pushes` | 4 | 1 | 0 | 0 |

The OpenZeppelin deployment `bb1` schedule carries a return label into
its helper. Lean checks the full live stack and ordered effects under
arbitrary shared label bindings and replies. The proof assumes sufficient
funding and shared execution outside the window. Changing the pushed
label in the regression loses the certificate.

Three EVM `block-cse` windows now verify. The exact scalar-island proof
checks WETH `bb78` and the Morpho constructor `bb0` for every incoming
stack and gas budget at the scalar island. The shared contexts contain
a direct Cancun `ECRECOVER` call in WETH and paired constructor code-tail
reads in Morpho. The relocation check decodes both assembled images and
binds the reads to shared constructor arguments. The parser and shared
context executor remain trusted. Morpho `bb284` uses the contextual
peephole proof with a gas-insensitive shared continuation.

For OpenZeppelin `load_storage_bytes`, a direct jump now retains the
same typed rounded-extent computation as a constant false guard. For
Morpho `extSloads`, the sole incoming edge to the increment follows
the false arm of a comparison against a right-shifted word. Lean checks
the unique edge in the exported graph and the branch equation for all
defined 256-bit operands. The typed producer-to-edge binding remains
trusted. Both MIR checks are unpriced. The regression with a second path
into the increment loses the proof and produces a Rust-replayed mismatch.

Pinned Rust replay agrees on the WETH invalid-signature revert and
out-of-gas run, and on Morpho constructor success with an owner word and
revert with missing arguments. Direct MIR replay checks short, long
and invalid OpenZeppelin storage encodings. With an initialized heap,
`extSloads` returns the same two storage words or empty array on both
sides, and rejects truncated and maximal-length calldata.

The remaining `reorder-pushes` capture changes the balance at a later
`GAS; STATICCALL` in Morpho `bb340`. Its proof still needs a priced
schedule through the immutable read and recovery policy. The other
open `block-cse` capture at `bb103` needs a proof that a deleted scratch
store repeats the same word already in memory. The remaining
`memory-dse` and GAS-dependent MIR counts retain their prior obligations.

| Artifact | SHA-256 |
| --- | --- |
| Pinned retry compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Pinned independent Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `8b921729a59d112c6edd4ef292e20387c366d495cd5a1d813444c273dcab952d` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |
| `target/tv-pass-gaps/remaining.json` | `e2b9db0a64e35b96805eb9675d51d745c1ee11b4e8ec0da46f44191e50215327` |
| `target/tv-pass-gaps/rust-replay.json` | `1726d6ffd565fbd2ae4219c70dddd45a05f294633a91ffb54e03a7d8aa948ef0` |

The join records complete per-pass counts and hashes of the six reports
in `target/tv-pass-gaps/`.

### Completed block CSE, check elimination and PUSH scheduling

Five serial Morpho Blue retries match the frozen capture IDs, checked
regions and both raw input hashes. The saved audit now verifies
**2,195 of 2,228 (98.5%)**. All 33 remaining checks are unsupported.

| Layer and pass | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| EVM IR `block-cse` | 10 | 0 | 0 | 0 |
| MIR `check-elim` | 7 | 0 | 0 | 0 |
| EVM IR `reorder-pushes` | 5 | 0 | 0 | 0 |

In `bb340`, three `DUP` instructions replace literal pushes of 128.
Lean checks the constant's provenance at every incoming edge to each
edit, the checked stack step and the unchanged fork charge. The matched
region includes the immutable read, `GAS` and `STATICCALL`. Its logical
interaction proof uses a shared immutable binding and shared replies.
The constant-copy proof does not model Amsterdam's two-resource gas.

The `bb103` scratch-store proof retains the earlier write at offset zero
through a disjoint write at offset 32 and memory-preserving effects.
Lean checks that the deleted store writes the same word to offset zero.
The byte-memory laws establish idempotence after expansion and preserve
the known word across disjoint writes. The contextual theorem assumes
sufficient gas and a handler that implements those memory operations.
The regression rejects both a different stored word and an overlapping
intervening store.

The remaining `reorder-pushes` window in `bb340` preserves its live stack
and the ordered memory request. Its unchanged suffix reads a shared
immutable and forwards its `GAS` sample directly to Cancun `ECRECOVER`.
Lean checks the two call transitions under an explicit funded policy.
With both forwarded budgets covering recovery, the same input yields
the same result and 3,000-gas child debit even when the requested gas
differs. The schedule uses the captured incoming height of one. Physical
funding across the parent trace and arbitrary gas thresholds remain
outside these region certificates.

The MIR `_accrueInterest` proof checks the sole-predecessor chain back
to the false arm that clears the removed disjunct. The `extSloads`
proof uses the retained entry allocation checks and the loop's taken
length comparison to check increment overflow, slice bounds and the
shift-index limit. The typed producer-to-edge binding remains trusted.
The checked CFGs preserve the ordered unpriced effects and direct calls,
including shared gas and message replies.

Independent Rust replay assembled both EVM IR sides with the same
concrete immutable slot. The `bb340` constant-copy pair agreed exactly on
signed authorization and invalid signature. The schedule preserved both
outcomes and left three more gas. The scratch-store pair preserved market
creation with eight more gas and matched the short-calldata revert.
Direct MIR replay agreed on the funded interest-rate call, and on
`extSloads` for the two-slot and empty inputs and the maximal-length panic.
The latter replay uses a common driver that constructs the input slice.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Independent pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Updated window exporter | `c74c90a2fbdcd3f55b37bac2f9fe5244b949201c81339839da8319a7d92ecf00` |
| Checker on Lean 4.34.1 | `89b02021d56b605c05e8adb1c85ce45345329b8d844515d31a680d8b808521f4` |
| `target/tv-five/remaining.json` | `9febd4e4687ca7a88eae8ebbc7ff4cb2d114863c182a976b5f6c4d932d108d3d` |
| `target/tv-five/rust-replay.json` | `e0514328a1bd2d45bc729e435fc823a1b72ffa6e3f1274802448db802559a20b` |

The join retains the three original corpus fingerprints and records the
proof mode, exporter and raw input hashes for each retry.

### Complete pinned MIR integer cleanup

The serial `evaluate --all --pass integer-cleanup --timeout 30 --seed 0
--require-verified` run verifies **35 of 35** captures. All capture IDs and
both raw MIR hashes per capture match the frozen audit. The ABI, creation
bytecode and runtime bytecode match between plain and capture compilation
for all three contracts.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 7 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 7 | 0 | 0 | 0 |
| Morpho Blue | 21 | 0 | 0 | 0 |
| Total | 35 | 0 | 0 | 0 |

The ordinary typed MIR checker closes the remaining WETH `permit` and
eleven Morpho functions. Lean checks the unsigned bounds on accepted
branches, a non-wrapping subtraction with a bounded minuend, low masks,
boolean widening, and masks whose discarded bits are shifted out. For each
guarded edit it checks that the use cannot be reached from entry or from
the operand's definition without crossing the accepted edge. The second
start point prevents reuse of a stale guard after a loop redefinition.
The normalized CFG certificate checks the selected function and its
direct callees under shared logical frames. It retains ordered
`GAS`, message and state requests with shared replies. Attachment of
the checked equations to the exported MIR producers and branch arms
still relies on the typed importer. Pricing, external callback execution
and ABI-to-bytecode correspondence remain separate obligations.
The regression widens an eight-bit guard and checks that
the resulting rewrite loses its proof. Lean and independent Rust replay
agree on the different return and storage observations.

Pinned Rust replay checks the two emitted snapshot pairs after the same
remaining compiler pipeline, including deployment to bind Morpho's
immutable domain separator. Fourteen Cancun fixtures agree on status,
return data, refunds, accounts and logs. These include WETH's invalid
signature, Morpho's funded flash loan, signed authorization, interest
accrual, the fee update and rejected paths for the other seven Morpho
entries. The ordinary flash loan leaves 493,707 gas before and 493,721
after. A separate fixture with a gas-observing token succeeds on both
images and writes different values, 464,473 and 464,487, to token storage.
This distinguishes the physical executions with arbitrary child code.

The saved corpus audit, updated by matching the twelve new proofs to
their original captures, verifies **2,207 of 2,228 (99.1%)**. The 21
remaining captures are unsupported. The largest remaining group is
MIR `memory-dse` with five.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `981fdb72659568bf2f5e6318a8a49a6ba506f3ba1b4e176ffe67fabb64f237fd` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Solady WETH input | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` |
| OpenZeppelin ERC20Mock input | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` |
| Morpho Blue input | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` |
| `target/tv-integer-final/fresh/results.json` | `3906a0b05650f8ba28a263613af8c4a004807a6bcb11771953a30417b79a7f70` |
| `target/tv-integer-final/remaining.json` | `09794879b1845dba841f3a948ce5e92d122bbe43bd8680c8e864bd0bb461bf7c` |
| `target/tv-integer-final/rust-replay.json` | `7f8a25f1fa633eefe0a9a5dbdc419db4cd1adc336488d38086197e717d30ff42` |

### Complete pinned MIR memory DSE with a valid heap

The serial `evaluate --all --pass memory-dse --timeout 40 --seed 0
--valid-heap --require-verified` run verifies **10 of 10** captures.
Every capture ID and both raw MIR hashes match the frozen census. The
ABI, creation bytecode and runtime bytecode match between instrumented
and plain compilation for all three contracts.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 1 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 1 | 0 | 0 | 0 |
| Morpho Blue | 8 | 0 | 0 | 0 |
| Total | 10 | 0 | 0 | 0 |

For `extSloads` and `load_storage_bytes`, the paired memory states
retain equal size and agree outside bytes 64 through 95. The kernel
checks erasure of the active cursor store, preservation by paired
memory expansion, writes and storage reads, and equality of reads at
the proved disjoint intervals. This relation is preserved through
arbitrary loop iterations. The returned ABI range starts at the heap
floor minus 32 and is disjoint for every payload length. For the
storage-string helper the relation continues into both direct callers,
`name` and `symbol`, through their byte-return operations. Its standalone
internal return exposes the changed memory word.

In `liquidate`, the kernel checks that the scratch word remains active
and equal between the original store and its redundant repeat, including
across the returning arithmetic helpers. The composed typed graphs
include both changed transfer helpers. Their post-call cursor reloads
reuse the recorded cursor under the initialized-heap premise for each
affected activation. GAS, calls and their replies remain shared logical
effects. The typed exporter still binds the graph, branch operands and
read ranges to the original MIR. The logical heap layout requires aligned
memory within 64 KiB with the cursor word active, a valid cursor for
transfer reuse, and a shared heap-floor binding of at least 128 for the
private-store proofs. Physical ABI establishment and gas refinement
remain open at the corpus level.

Pinned Rust replay matches short and multiword ERC20 string returns,
empty and nonempty storage arrays, both transfer helpers with empty,
true and false token responses, and successful emitted `liquidate` with
and without a callback. Both liquidation images return the same two
words and publish the same state and log. The after image uses six more
gas in each fixture. The standalone string helper and both transfer
helpers at a zero cursor produce the expected memory differences
outside the proved scope. A regression returns the erased slot itself
and confirms that the changed bytes lose the proof and replay in Rust.

The saved default audit stays at **2,207 of 2,228**. The five additional
scoped certificates bring the combined count to **2,212 of 2,228**, with
16 captures still awaiting a certificate.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Checker on Lean 4.34.1 | `63d64883ffd62bbff0acba45810f5c21b46b4fa097ca758c9f490c9137f94714` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| `target/tv-memory-dse-final/fresh/results.json` | `b5545d086c8fd379cab244796e74a288d14cd36e6242d96445f440faf248988e` |
| `target/tv-memory-dse-final/conditional-coverage.json` | `439abd466c677f2b6200a0f4163ccb939b94a8b63c62efc9732ed8a25f4276d2` |
| `target/tv-memory-dse-final/rust-replay.json` | `ab6e6b1d94950af758d1ca00ee94a3f7c8455c7a156fd9c84102390323257978` |

### Complete pinned MIR CSE with checked caller heaps

The default serial sweep verifies 45 of 48 captures. The three
unsupported checks select `createMarket`, `setAuthorizationWithSig`
and `_accrueInterest` from a single Morpho Blue before/after pair.
The serial `evaluate --all --pass cse --timeout 40 --seed 0
--valid-heap --require-verified` sweep verifies **48 of 48**. All capture
IDs and both raw MIR hashes match the frozen census. The ABI, creation
bytecode and runtime bytecode match between plain and instrumented
compilation for all three contracts.

| Contract | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 4 | 0 | 0 | 0 |
| OpenZeppelin ERC20Mock | 6 | 0 | 0 | 0 |
| Morpho Blue | 38 | 0 | 0 | 0 |
| Total | 48 | 0 | 0 | 0 |

The initialized-heap CSE certificates check the active words and their
preservation between producers and removed reloads. The resulting
normalized action graphs retain GAS, messages and state effects under
shared replies. The proof assumes defined typed inputs and aligned
memory within 64 KiB. The typed exporter still binds raw operands
and steps to the checked graph and address ranges.

In the authorization capture, forwarding a reload exposes the same
immutable calldata word checked during ABI decoding. A second width
projection checks the unsigned guard on that word. It proves the 160-bit
mask and boolean widening identities after forwarding, so both sides
reduce to the same typed actions. Widening the admitted range by one
loses the corresponding certificate in the regression.

Both captured MIR modules have eight direct call sites for
`_accrueInterest`. The checker retains all incoming edges up to each
site. Each public wrapper advances its cursor by 160 bytes through the
market decoder and preserves the cursor until the internal call.
Lean checks that a successful direct activation installs arguments and
locals while carrying this cursor into the callee. A regression
inserts a write of zero to byte 64 before a synthetic call. It loses
the caller certificate and Rust independently returns 17 before CSE
and 7 after CSE on that malformed logical heap.

For each CSE snapshot's emitted runtime, Lean and Rust check the
heap-producing dispatch prefixes for `createMarket`,
`setAuthorizationWithSig` and the eight public routes below. The
prefixes establish the cursor at 288. The authorization cut relocates
from PC 6695 to 6639. All other cuts are at PC 1442. The prefixes have
the same exact debit on both sides for matching selectors, zero call
value and the recorded calldata bounds. Rust confirms each debit and
out-of-gas one unit below it.

| Public route to `_accrueInterest` | Prefix gas |
| --- | ---: |
| `accrueInterest` | 185 |
| `setFee` | 240 |
| `supply` | 176 |
| `withdraw` | 280 |
| `borrow` | 236 |
| `repay` | 222 |
| `withdrawCollateral` | 258 |
| `liquidate` | 220 |

Pinned Rust replay runs the exact MIR pair with initialized heaps and
the two emitted snapshot runtimes. It exercises market creation with
a nonzero IRM and a child storage write, successful signed
authorization, two authorization rejection cases, and interest
accrual through both the public wrapper and the internal MIR body.
The before and after observations match within each MIR fixture and
the emitted pairs agree on status, return bytes, refunds, accounts
and logs. The funded emitted creation and authorization fixtures use
118 and 67 less gas respectively after CSE. General metering and
correspondence from the emitted prefixes to every subsequent action
remain separate obligations.

The saved default corpus audit remains at **2,207 of 2,228**. With
the five scoped memory-DSE certificates and these three scoped CSE
certificates, the combined count is **2,215 of 2,228**, with 13
captures awaiting a certificate.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Final MIR checker on Lean 4.34.1 | `6771a05cae5ece48a085d038514e779ac73e5bd15ed1445c61729fa8bc84f971` |
| Checker during the emitted entry runs | `31234cc11ab85787637e978bc86a02a7d7b5e149ae50cc6eeccabfec781b411c` |
| `target/tv-cse-complete/baseline/results.json` | `1cc89d206fb345867a54b9002ae1be508bbd833490ff230bb533e8eaff03863d` |
| `target/tv-cse-complete/fresh/results.json` | `f144589bb9a7df25e6d2ab73ac6696d246286114337d859c969537f2b7cf0a68` |
| `target/tv-cse-complete/heap-entry-reports.json` | `315c77d1a1643ab75e27ed70df14029356ebb1105885cec83ba421bfb0440a6b` |
| `target/tv-cse-complete/rust-replay.json` | `37fe7bb7ac7dc3cd1ae23c3f191c0c221bba045082c1c3dafadf11bb9561a346` |
| `target/tv-cse-complete/conditional-coverage.json` | `f6cca646a7371fc277d32a840f38da0b79abdb20395825674d781187bb24c7b7` |

### Complete pinned MIR induction and word-sequence checks

The pinned Solady WETH, OpenZeppelin ERC20Mock and Morpho Blue rerun checks
all eight selected captures with the default validator, a 40-second budget
and seed zero. It matches the frozen capture IDs, both IR fingerprints,
and each case's archive, input and compiler output fingerprints. The
compiler emits identical ABI, creation bytecode and runtime bytecode
with and without capture. WETH has no captures for either selected pass.

| MIR pass | Previously verified | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| `indvar-simplify` | 0 | 2 | 0 | 0 | 0 |
| `word-sequence` | 4 | 6 | 0 | 0 | 0 |

For ERC20Mock's `load_storage_bytes` and Morpho's `extSloads`, Lean
checks that the counted loop and the two carried addresses agree for
each logical iteration budget. Both cursors use modular word arithmetic.
The first cursor is injective up to the exit sentinel. Its stride is
one for the storage string. For `extSloads`, the kernel checks that
every path to the preheader since the count was defined crosses the
accepted length guard. The guard bounds the count times 32 below
`2^256`, even if adding it to the calldata base wraps. The second
cursor advances by 32 and does not control the exit. The induction
preserves the ordered effects, failure reasons and terminal state under
the same per-iteration handler. The typed exporter and structural
matching still bind the certificate to the actual loop operands,
shared effects and unchanged surrounding control flow.

For Morpho's `createMarket`, the kernel checks the masked XOR blend
against the complementary masked OR for arbitrary defined words. It also
checks the rounding identity used by the reachable transfer helpers.
For `liquidate` and its reachable direct callee, Lean checks both
unsigned shift-to-threshold branch equations and keeps the shifted
value available on the path that still uses it. The typed CFG proof
checks the preserved action order with shared GAS samples and message
replies, without assigning physical gas prices or binding callbacks.

Pinned Rust replay compares the original MIR for short, multiword and
empty ERC20Mock strings, and for empty, populated and truncated Morpho
calldata. Changing the Morpho memory cursor's stride from 32 to 64
loses the certificate. Rust then reads output values `[11,29,11]`
before the pass and `[11,0,29]` in the changed artifact. The Rust EVM
also executes the emitted runtime from each of the two word-sequence
snapshots with funded fixtures. Market creation preserves the packed
fee, updates the timestamp and records the IRM's child storage write.
Both liquidation fixtures call the IRM and exercise fee and remaining
collateral branches. The liquidation snapshots emit identical runtime
bytes. Paired replay agrees on status, returned bytes,
refunds, accounts and logs. Market creation uses 12 less gas after
the pass in its fixture. These runtime observations cover the recorded
worlds. Metered correspondence from MIR to emitted bytes across
arbitrary inputs and gas limits remains open.

Joining these four default proofs with the saved pinned audit gives
**2,211 of 2,228** default certificates. Including the eight scoped
memory-DSE and CSE certificates gives **2,219 of 2,228**, with nine
captures still awaiting a certificate. Two are EVM IR `late-word`,
one is EVM IR `peephole-early`, and one each is MIR `call-cleanup`,
`licm`, `lower-immutables`, `sccp`, `specialize` and
`word-sequence-early`.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `26caf6a8444089a58a1f50789301282e45a29b344c5c3d66a4cfebbf5eec4a9b` |
| `target/tv-indvar-word-final/baseline/results.json` | `e3d4c27c3234316c7cd62962457d2c6c239822e91cf2287f4a0310a66c3e9c07` |
| `target/tv-indvar-word-final/fresh/results.json` | `b0d5cc6fc28fb961bd549ffc24b41a7868b17e0df7b5ff2831b56455d4b0cbcc` |
| `target/tv-indvar-word-final/rust-replay.json` | `9a9c3a444342c4c57137db93ab8d7809dff536d70fbda8c86bae6a04a81a571b` |
| `target/tv-indvar-word-final/extSloads-stride64.json` | `5a009a38b86beb2b94448264e89159f88a586852d82620e34fdc4dcdbf3d6872` |
| `target/tv-indvar-word-final/coverage.json` | `0403462cfabc961648afa9409bc06ec18b3d689c462c7badbf40b34639490e37` |

### Complete pinned MIR capture coverage

The default validator verifies all 17 captures for the six selected MIR
passes in the pinned Solady WETH, OpenZeppelin ERC20Mock and Morpho Blue
corpus. The serial rerun uses a 40-second budget and seed zero. Each
capture ID and both IR fingerprints match the frozen audit. The cases
also match the frozen archive, input and output fingerprints. Enabling
capture preserves ABI, creation bytecode and runtime bytecode.
The rerun uses the pinned serial retry toolchain recorded below.

| MIR pass | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| `call-cleanup` | 1/1 | 0 | 0 | 0 |
| `licm` | 1/1 | 0 | 0 | 0 |
| `lower-immutables` | 1/1 | 0 | 0 | 0 |
| `sccp` | 12/12 | 0 | 0 | 0 |
| `specialize` | 1/1 | 0 | 0 | 0 |
| `word-sequence-early` | 1/1 | 0 | 0 | 0 |

The six new certificates cover these changes.

- `call-cleanup` checks the word comparison against the i1 comparison
  in Morpho `setAuthorization`. Only operands proved to be zero or one
  lose their widening. Lean checks the bound, both operand orders of
  the comparison, and the identical word written to storage and the
  event buffer.
- `licm` checks the hoisted slice-base extraction and full-width pointer
  casts in Morpho `extSloads`. The operands are defined typed arguments
  or SSA values that dominate their uses. No pointee is read by these
  projections. The kernel checks the projections, dominance witnesses
  and the matching cyclic graph of ordered calldata, storage and memory
  actions.
- `lower-immutables` checks the Morpho constructor's semantic store
  against its full-word memory write at byte 192. The constructor is
  absent from the checked runtime call closure. The memory-action
  equality uses the fixed frame-free staging layout; arbitrary backend
  placements and deployment placeholder patching are separate
  obligations.
- `sccp` checks WETH `permit` after eliminating constant branches
  and restricting phi groups to reachable predecessors. The remaining
  effects, including the GAS sample and precompile call, are compared
  with a shared handler in logical, unpriced execution.
- `specialize` checks Morpho `decode_calldata_type` at all ten direct
  call sites in the two independently exported modules. Each passes
  offset 4 and the targeted callee has no entry binding of its own.
  The kernel checks the inventory of supplied literals, the typed
  argument-read equation, and the specialized body's control flow and
  effects. The proof scope is activations through those callers.
- `word-sequence-early` checks the boolean multiply against the
  zero-arm select in ERC20Mock `store_storage_bytes` for both flag values
  and arbitrary words. The cyclic CFG proof preserves the storage
  writes and failure paths under the shared action model.

The pinned Rust EVM replay executes the WETH runtimes from the exact
SCCP snapshots. A signed permit succeeds on both sides, and invalid or
expired permits revert with the same bytes. The concrete successful
call uses 21 less gas after SCCP. Independent Rust MIR replay compares
short and multiword storage overwrites, empty and populated storage
loads, constructor initialization and rejection, authorization set,
clear and rejection, and clean or dirty market decoding at offset 4.
The constructor's domain separator matches the separately computed
hash. Moving the store to byte 224 loses the proof and changes the
replayed memory. Changing one decoder caller to offset 36 loses the
caller-inventory certificate. Rust replay at that offset returns
different decoded words, as expected outside the admitted call domain.

Joining the six default proofs with the saved full audit gives
**2,217 of 2,228** default certificates. Including the eight scoped
memory-DSE and CSE certificates gives **2,225 of 2,228**. The remaining
three captures are all EVM IR, with two in `late-word` and one in
`peephole-early`.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `0e0f7dab33d00d7fa726477ae07c39f083f24f5fc82a18b92a9e538f04228825` |
| `target/tv-mir-final/fresh/results.json` | `8b95b36de1535bbb8083ece480a1fda7c9bf0e6db5013ad29f437dba69c8fb35` |
| `target/tv-mir-final/rust-replay.json` | `21f4aa28ae2e8e632b41d5bcaff2e81d23e761107ccfd695bfd1b7e4b23ea57a` |
| `target/tv-mir-final/immutable-slot224.json` | `5ca20bb9dc333491a1e8bbb8067d9ad5a9fa7c876d634b6498120a949bfbee2c` |
| `target/tv-mir-final/specialized-caller36.json` | `16101383f5649d4b8b7f985dc519e14ccae06f15623be01f7098db26f052c97e` |
| `target/tv-mir-final/coverage.json` | `a7560aa0051020062c7e2ffb9a9d8354a478a1a686765921a940a1aa3d4a5eb6` |

### Complete pinned EVM IR capture coverage

The serial rerun uses the pinned Solady WETH, OpenZeppelin ERC20Mock and
Morpho Blue inputs, seed zero and a 40-second budget. It matches the
frozen capture IDs, both IR bytes of each pair, and the archive,
input and compiler output fingerprints. Plain and capture compilation
emit identical ABI, creation bytecode and runtime bytecode. The
evaluator records the default result separately from the opt-in
`--funded-calls` retry.

| EVM IR pass | Default verified | Default unsupported | Funded retry | Combined |
| --- | ---: | ---: | ---: | ---: |
| `late-word` | 17 | 2 | 2 | 19/19 |
| `peephole-early` | 34 | 1 | 1 | 35/35 |

The run has no timeouts or proof errors. The three scoped certificates
cover Morpho `bb111` for both passes and `bb407` for `late-word`.
Lean checks the independently exported window's stack and ordered
effect requests. The proof preserves the world and live stack on
each reached exit and leaves at least as much parent gas. The
certificate binds the shared suffix beginning with `GAS; CALL` or
`GAS; STATICCALL`. Where the source reaches that boundary, Lean
composes the window with both actual Cancun instruction transitions.
The kernel checks the GAS price, input and output expansion,
account-access charges, EIP-150 forwarding and the resumed parent
stack, returndata, memory and journal. The model requires a
zero-value message, known code, admitted stack and depth, the shared
physical context at the cut, and sufficient original gas to pay
the call and stable child debit. The child policy supplies a common
success flag, returndata, journal and work, and a fixed actual debit
at every funded forwarding budget. The trusted block-export and
handler bindings connect the logical prefix to the cut. The
certificate ends when the parent resumes.

Pinned Rust replay assembles both complete snapshots and a copy of the
original with only the selected block replaced. The snapshots bind the
same immutable words. Lean independently checks the two opcode bytes
at all nine measured cuts in the assembled images. On the stable
fixtures, Rust matches the message arguments, input and returned
bytes, successful parent outcomes, accounts and logs. The isolated
changes save the measured gas below at the call cut.

| Pass and block | Public route | Isolated gas saved | Gas-reading child before | Gas-reading child after isolated edit |
| --- | --- | ---: | ---: | ---: |
| `late-word` `bb111` | `createMarket` | 8 | 363,296 | 363,304 |
| `peephole-early` `bb111` | `createMarket` | 6 | 363,382 | 363,388 |
| `late-word` `bb407` | `withdrawCollateral` | 2 | 481,063 | 481,065 |

The gas-observing child fixtures distinguish the complete before and
after images as well. The two `createMarket` pairs commit different
values to the IRM's storage. The static oracle in
`withdrawCollateral` branches at the measured gas threshold, causing
the original parent to revert and the candidate to succeed. These
executions fall outside the stable-child policy.
Lean checks the isolated child executions at the measured budgets
and reproduces the stored words and oracle stop reasons.
Full-parent Lean checks of these observer fixtures timed out at 45
seconds per invocation.

The joined saved corpus now has a certificate for **2,228 of 2,228**
captures. It contains **2,217 default certificates** and **11 scoped
certificates**, including the eight heap or caller certificates and
these three funded-call certificates. There are zero captures awaiting
a certificate under the recorded scopes. Universal metered
correspondence from ABI entry through the remaining parent code,
and arbitrary gas-observing callbacks, remain open.

| Artifact | SHA-256 |
| --- | --- |
| Pinned compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Compiler launcher | `c935a2bf85933ee1790810177538c159d5a974d89f383b5efb73e88236f5d165` |
| Pinned Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Checker on Lean 4.34.1 | `1f1d54b3e880f7653fcfb61eb6b81c2b256e5f0b086450e3c78bd4c42d3f1b4e` |
| `target/tv-evmir-final/final/results.json` | `8229f256308c5e90a0882cf8d2a7f052ccb45c8bd439b8b9022f4d7117debe4f` |
| `target/tv-evmir-final/rust-replay.json` | `bcfe8b1ba3cbfdc524ff8c079b399b7db61b6255f1cd1bc5c98e0ae3649919f3` |
| `target/tv-evmir-final/physical.lean` | `75cba96ec7430a68b81faf6c06be9b15d77b76099bc1d3d9428bb2a3d23b6a18` |
| `target/tv-evmir-final/physical.log` | `91c930bb04cab701bc868691bc968b1d6892635233f1be5e3d694b29fd277381` |
| `target/tv-evmir-final/child.lean` | `80645f19c7caf863876158838667aa34b7636a8e1338a2b9c4e9de7d9e69c30b` |
| `target/tv-evmir-final/child.log` | `c6889c9e131de8f92d717ddf6d94e8d126188f6089a1f573ffa5cfcb46490831` |
| `target/tv-evmir-final/coverage.json` | `32743030412c3ab7b1830082e3a81c4ca3d964413f11b7c261618959d1539fce` |

### MIR CFG checks after an import timeout

The earlier three-second census timed out on 23 Morpho MIR `cfg-simplify`
captures before symbolic import returned a pair. Their reports have no
canonical input hashes. For a function with a changed block or transfer
layout and matching declarations, the CLI now attempts the independently
exported typed CFG certificate after an import timeout. The text check
selects a prover. The typed export and Lean certificate supply the evidence.
The regression forces the import timeout on a real storage loop rewrite and
checks that the CLI produces the same proof as the ordinary check.

The serial `evaluate --all --pass cfg-simplify --timeout 3 --seed 0` run
selects both IR layers. Its capture IDs and both raw IR hashes match the
previous full audit. The compiler and input fingerprints also match, and
plain and capture compilations produce identical ABI, creation bytecode and
runtime bytecode. The three-second budget still imposes a limit on the
largest typed proof stages.

| Layer and contract | Captured | Verified | Unsupported | Timed out | Errors |
| --- | ---: | ---: | ---: | ---: | ---: |
| MIR Solady WETH | 33 | 31 | 0 | 2 | 0 |
| MIR OpenZeppelin ERC20Mock | 30 | 30 | 0 | 0 | 0 |
| MIR Morpho Blue | 81 | 49 | 0 | 31 | 1 |
| EVM IR OpenZeppelin ERC20Mock | 3 | 3 | 0 | 0 | 0 |
| EVM IR Morpho Blue | 4 | 2 | 2 | 0 | 0 |
| Total | 151 | 115 | 2 | 33 | 1 |

| Artifact | SHA-256 |
| --- | --- |
| Checker on Lean 4.34.1 | `2ed310c9123682ef1481ec9e66a5bf6a9d6f6109c1e7f259cd4c40e1f8fa629b` |
| Independent Rust replay | `857e527dae753105ba83cbf5e55d8632d5062699d3dbfecbc643d03879d24008` |
| `target/tv-cfg-import-recovery-full/results.json` | `aefb6b8de507010d67955fba1bfd345c2eda867a56132eaa85e5fcbc05a60af5` |

All 34 remaining MIR records verify on serial retries through the ordinary
`--function` entry with a 20-second budget per Lean invocation. That includes
the record that reported a process error in the initial run. Every retry uses
the typed jump-chain certificate. Lean checks the matched transfers, ordered
effects, live SSA operands, simultaneous phi writes and the admitted direct
callee graphs. The theorem quantifies over logical work bounds and shared
handlers, including their gas samples and message replies. Parser/schema
export and action binding remain trusted. Physical gas and ABI or backend
placement require additional correspondence proofs.

Both remaining EVM IR captures verify with `--entry-trace` and up to 120
seconds per Lean stage. For `bb456`, the checked graph follows the stack-held
return address where the rewritten block uses a dynamic `JUMP`. For `bb239`,
the graph checks the conversion from a label push and inline `JUMPI` to the
structured branch. Both graphs start at the physical entry with an empty
stack and cover the captured label on both sides. The kernel checks stack
bounds, label provenance and the sequence of shared interaction requests.
The proof assumes shared call replies and leaves physical gas unpriced.

| Entry report in `target/tv-cfg-import-recovery-retries/` | SHA-256 |
| --- | --- |
| `morpho-blue-000.json` for `bb456` | `233aeb1d6f4a3e779caf1e1655085b3c3d813f2fe9c729e714f5f1fa36f494a5` |
| `morpho-blue-002.json` for `bb239` | `35cc6c46aa12b8320954fd6fe4abcf059a8c34b3c8d8a062b28fdd83b10f82c9` |

Joining by capture ID verifies 144 of 144 MIR records and seven of seven
EVM IR records, with zero remaining unsupported checks, timeouts or errors
in the join. The join adds 25 previously unverified records to saved corpus
coverage, bringing it to 2,071 of 2,228. The three-second census above keeps
its original counts. `target/tv-cfg-import-recovery-retries/result.json`
records all 36 retries and their proof report hashes. Its SHA-256 is
`46991a7cdc33dd1f783f804301a0618a413ac8d8e5212f805cf0b9e131415357`.

Independent Rust replay runs both captured Morpho `createMarket` MIR
wrappers and the pinned deployed runtime with the zero-IRM success fixture.
Both MIR runs complete six stores. All three executions agree on the final
storage, event and empty return data. Short calldata reaches the same empty
revert with no storage changes or logs. This compares concrete observations
at ABI entry and terminal completion for two fixtures. General MIR-to-bytecode
correspondence and MIR gas pricing remain open. The replay result at
`target/tv-cfg-create-market-replay/result.json` has SHA-256
`059873de06f41adc6708cd72ab13c402d831966ecc6a01e2ffd8df726272b2ec`.

### Stack-carried continuations

The physical indexed-entry certificate also tracks literal words through
PUSH, DUP, SWAP and untouched stack suffixes, retaining the top 32 facts.
The kernel connects each abstract stack motion to the bytecode interpreter,
including the parent's stack after CALL or CREATE resumes. Branch conditions,
world state and child responses remain arbitrary. Closing the graph proves
that every path to the table crosses a checked selector producer, with the
existing code-prefix and final-image assumptions.

The Solidity dense-switch regression shares an internal storage-reading helper
between two public functions. Its original emitted bytes receive physical-entry
coverage. Redirecting the second function's return address into the table
removes that coverage while preserving the local guard proof. Independent
raw-byte replay confirms a changed output and storage write for `other(0)`.
Compiling with and without validation preserves ABI and both bytecode outputs.
The physical-entry checker also tracks some arithmetic-derived targets, and
a separate metered proof checks a supplied spill slot. Automatic backend
placement correspondence remains open.

The continuation certificate independently exports source label pushes and
dynamic jumps. The proposed graph associates each reachable source point with
the tags on its stack. Lean checks the entry, stack operations, both successors
of each branch, and the destination of every dynamic return against the source
graph. Ordinary operands must be untagged. The proof shows that a finite shape
and a full shadow stack track the same tags, and that changing the addresses
of tracked labels cannot change the operands of an admitted consumer.

After this check, the abstract graph replaces a label push with a dummy word
and a resolved return with a pop to its checked destination. The CFG proof
checks the resulting pair for every incoming height and logical work bound.
Physical PCs and exact gas remain outside the proof. Code-image observers,
external messages and dynamically computed jump destinations are excluded.

The empty-calldata WETH deposit slice from the pinned capture checks the
return push redirected from `bb36` to `bb27`. The proof starts at that push,
includes the storage and log effects of the helper, and follows the return
into the continuation. Redirecting it to the error block changes success to
revert, confirmed by the kernel and independent Rust execution. The full
dispatcher includes external message paths outside this certificate.

A serial recheck of the 159 frozen `cfg-simplify-early` regions whose exports
previously rejected a stack-carried label verified four at eight seconds per
proof. Another 15 timed out and 140 remained unsupported. Retrying the ten
smallest timed-out graphs at 25 seconds verified seven more, for 11 verified
and eight still timed out. ABI, creation bytecode and runtime bytecode matched
for all three corpus contracts.

### EVM interaction traces

The interaction trace route extends the continuation certificate for
`CALL`, `STATICCALL`, `EXTCODESIZE` and `GAS`. It checks each opcode's
stack arity against the typed request decoder. The relocation proof checks
that these requests cannot observe a stack-carried label. The call decoder
uses the same zero-extended byte reads as the state interpreter.

The proof stops before the reply at an arbitrary request ordinal. Earlier
requests use shared responses and the remaining code uses shared
position-independent handlers. This compares every finite request prefix
and distinguishes a halt before the specified request. It observes calls
before admission and checks their requested gas. Actual parent and child
gas, code-size replies, deployed code identity and reentry remain separate
obligations. The CLI requires explicit `--interaction-trace` selection.

The CFG certificate checks both the continuation and jump-chain projections
with indexed trees. Lean checks the subtree sizes and proves the lookups
agree with the original ordered rows at every index. The kernel still checks
every edge and opcode against the full source graph. Identical projections
use graph equality. When jump growth differs, the kernel checks the local
stack bounds before proving the projections agree. The generated tables are
used only in the kernel, so Lean skips executable code generation for them.

The serial recheck verified all 115 eligible frozen `cfg-simplify-early`
captures with a single 80-second proof limit. The median check took 12.2
seconds and the slowest took 50.5 seconds. A 230-point Morpho region that
previously timed out at 32 seconds now verifies in 6.5 seconds. The previous
mixed-budget run verified 10 captures and timed out on 105. Normal and
capture builds produced identical ABI, creation bytecode and runtime
bytecode for all three pinned contracts.

### Gas at a sampled CALL

The Cancun sampled-call proof starts at an emitted `GAS` followed by a
value-capable `CALL` with zero input and output offsets and lengths. It
derives the child budget from the physical gas sample, the account and
value charges, and the EIP-150 cap and stipend. Its result also covers an
unpaid `GAS` or `CALL`, a static violation, and depth or funds rejection.
The pair theorem needs matched gas and state at the `GAS` instruction,
including active memory and the account journal.

On the frozen WETH withdrawal, one `cfg-simplify-early` pair forwards
79,852 gas on both sides with 100,000 entry gas. Another pair spends 12 fewer
gas getting to the sample and forwards 79,840 before and 79,852 after. At
21,218 entry gas the first image of that pair runs out of gas at `CALL`,
while the second admits the call with the 2,300 stipend and succeeds. The
regression checks both pairs against the assembled bytecode using Lean and
the independent Rust replay. The prefix from ABI entry is replayed for these
inputs, and call admission is symbolic at the matched `GAS` cut.

### Compact PUSH recipes

The checker matches each recipe to consecutive instructions and successors in
the independently exported EVM graph. It runs the recipe on a private stack,
then `run_summary` lifts the result to every incoming stack. It proves the
temporary peak, the words left above the unchanged incoming stack, and the
exact local execution charge for the target fork. The projected graph retains
that stack guard and the resulting literal pushes. Adjacent matching pushes
can join the recipe when they reach the same peak before the next effect.

The CFG simulation checks both successors of a branch and every matched
action. It uses the supplied entry height bound, or checks every architectural
entry height when no bound is supplied. The default check uses gas-insensitive,
position-independent handlers. Both modes require enough gas for every reached
charge and admission check. Physical transfer prices and the compiler's
exporter and schema binding are outside the proof.

The recipe checker can compose its proof with continuation provenance.
Lean checks each stack-carried return from the original labeled graph.
Every recipe scan excludes the projected zeros used as relocation
placeholders. The opt-in interaction trace gives the continuation shared
replies to `GAS`, `EXTCODESIZE`, `CALL`, and `STATICCALL`. Recipe charges and
stack peaks remain checked. The proof compares the ordered requests under
those replies.

The entry trace independently imports the first physical block and uses
`matchingEntry` to instantiate the contextual theorem with an empty stack.
The same invariant checks every reachable continuation and temporary stack
guard. Immutable PUSH terms retain the exact slot and width, and share the
word supplied by deployment. They cannot be evaluated as literal recipes.
Deployed code identity and physical relocation charges remain outside the
certificate.

For `--entry-stack`, the kernel checks the two caller graphs independently.
`StackReachability.projected_cap` binds point zero to the physical entry and
an empty tag shape. Each projected successor preserves its certified height
bound, including both directions of a conditional and every resolved dynamic
return. The local compact PUSH theorem uses that cap with equal live-in
state. The caller certificates place no equivalence requirement on unrelated
rewrites in the prefixes.

For inherited returns, `caller_mask` checks the region's tagged stack slots
in every context reached by each entry projection. The regional projection
uses the slot depth as its logical identity, so the proof covers callers at
different physical offsets. At a transfer out of the region,
`inherited_return_word` recovers the actual address and the remaining stack.

Mixed compact PUSH and address-fold rewrites use `StackWords.invariant` to
prove the carried base word. A literal establishes the fact, stack shuffles
and the untouched tail preserve it, and every edge into the use must justify
it. The funded address-fold theorem checks the actual PUSH, DUP and ADD
sequence, including its temporary stack peak and charge.

Constructor entry traces match the exact instruction sequences for in-bounds
reads of a sole declared data suffix or the argument bytes appended after it.
The checker independently reads the assembled PUSH operands and verifies
the data suffix. The relocation lemmas derive the same bytes and argument
length under arbitrary code prefixes and shared arguments.

The pinned WETH `name()` capture checks the return-data path. With its next
literal push included, the compared Cancun sequences charge 6 and 12 gas and
both peak at two temporary words. The compiler's existing 1,023-word fixture
has no matching push to absorb the new stack peak. The original succeeds and
the compacted sequence overflows, confirmed by Lean and Rust execution.

At eight seconds per proof, the serial recheck verified 58 of the 103 frozen
`compact-pushes` captures that were previously unsupported. The new
certificate verified 48 and the existing stack-prefix route verified 10.
The other 45 remained unsupported. The ABI and creation and runtime bytecode
matched the pinned outputs for all three contracts.

A serial recheck of those 45 captures used an 80-second limit. All 45
remained unsupported with the original flags. The explicit interaction trace
verified eight captures, one WETH and seven Morpho, at every architectural
incoming height. Of the remaining 37, 20 lacked a sufficient entry-height
bound for the added stack slot and 12 had unresolved dynamic returns. The
normal and capture compiler outputs matched for all three pinned contracts.

The entry-height certificates verified 22 more. The last 15 verified after
checking eight inherited return paths, three constant address folds and
four constructor code-read paths. Across the serial rechecks, all 103 frozen
`compact-pushes` captures verified under their recorded proof conditions.

### Shared MIR tails

The certificate pairs source cursors instead of assigning one global
counterpart to every block or register. The source exporter binds each phi
input to its actual predecessor. The certificate checks all successors and
records which local pairs must hold equal values at each cursor. Each action
receives the same ordered operands. A successor's local pair must either
agree already and remain untouched, or be written at the same result
position by the matched action. Phi groups apply this test to parallel reads
and writes. Induction over logical work proves the same observations through
joins, loops and shared failure paths.

The importer and its typed action descriptors remain trusted. The theorem
quantifies a shared handler for each descriptor, with `GAS` and message
effects retained in order. Physical gas, ABI frames and runtime callback
binding remain separate obligations. The regression checks actual
`cfg-simplify` output that shares two storage-writing tails with distinct
local IDs. Independent MIR replay confirms the same storage and return
values on both former tails, and detects a rewrite that stores the wrong
local.

Literal `i1` branches are retained in the source graph. The kernel follows
their selected edge and the typed transition lemma establishes the same
predecessor as an unconditional jump. A flat product seeded by `undef`
starts with an empty field mask. The kernel tracks each inserted field and
requires a complete mask at every use outside the construction. The mask
lemmas use the interpreter's actual product update and undefined field
semantics. The certificate checks unchanged callees by equality of their
exported action graphs. It checks groups of points from changed functions
against one indexed table so the kernel can reuse the same source cursors.

The serial recheck selected 26 frozen `cfg-simplify` and `jump-threading`
captures that had failed structural matching on shared nodes. At eight
seconds per proof, 15 verified, five timed out and six remained unsupported.
A 20-second retry brought that total to 19. The current certificate verifies
all 26 with the 20-second proof budget. All three pinned contracts kept their
ABI, creation bytecode and runtime bytecode.

Matched word actions can use wrapping i256 addition and subtraction with
complementary constants. The kernel checks the normalized keys and proves
that the typed operations return the same word for every input. A callee
can also retain different full-word pointer casts. Both carrier graphs
must erase to the same checked graph, using an invariant that invalidates
cached copies when a loop overwrites their source. Four of the eleven
frozen egraph captures that previously required a loop invariant now verify.
They cover ERC20Mock `name`, `symbol` and the storage-bytes load and store
helpers. The regression replays a wrong subtraction through a two-iteration
loop in both interpreters.

An adjacent i256 increment and its overflow test can form one action with two
results. The kernel proves that `sum < previous` and `sum == 0` agree on every
word, preserving both the sum and the branch condition. That certificate
also verifies the frozen Morpho `extSloads` egraph rewrite. The regression
changes the zero test and replays the wrong result at the wrap boundary.

The CFG proof also compares power-of-two multiplication and division with
their shifts, doubling with a one-bit left shift, and high-bit masks with
their complement forms. It checks full-word behavior, including shifts at
or above 256. A mask sequence can discard its scalar temporaries only when
the source uses show they are private or dead. This verifies a sixth frozen
egraph loop capture, the word-scaled ERC20Mock storage-bytes store. The
regression independently replays a wrong shift count.

Same-phase carrier proofs also compose additive and subtractive word
offsets through full-width pointer casts within a block. The kernel checks
the original offset sequence against its proposed total at every input
word. The graph checks that the base and ordered memory effects match.
This verifies the frozen ERC20Mock constructor and another Morpho
`extSloads` rewrite. A changed store address is rejected and replayed.

Same-phase carrier proofs retain the exact types of slice and product
operations. That lets them prove all six frozen MIR CSE loop captures,
including the storage-bytes helper passed a slice and the constructor
that calls it. The proof checks which full-word pointer copies each path
may reuse. The regression changes the load address and reproduces the
wrong result on the original memory input.

Calldata size is a word from the current activation's immutable input.
The carrier proof shares this word across effects in the activation.
Volatile returndata size remains an ordinary operation. This verifies a
third frozen Morpho `extSloads` rewrite. The regression substitutes
returndata size and independently reproduces a different return value.

The serial recheck verifies all 19 previously unsupported loop-related
captures. It includes six CSE, two loop-layout and eleven egraph captures.
In ERC20Mock
`load_storage_bytes`, a right shift bounds the length, and the mask
preserves the bound. Lean proves the 32-byte rounding and header
addition stay in range, keeping the checked allocation and all its live
inputs. The last Morpho `extSloads` pair composes multiplication and
division identities, immutable slice-length projections, and check
polarity. The comparison can be reused from a single incoming predecessor
when no intervening definition changes its inputs. The kernel checks the
effect of both guard spellings, including their exact failure payload.

The checked MIR call table also supports direct recursive calls. A request
identifies its callee and typed operands, and the state resumes from that
callee's result. The kernel composes the checked bodies by induction on
the number of unfolded calls, with shared argument, entry and resume
handlers. The proof uses the logical MIR frames. ABI, physical frame
placement and gas follow their separate certificates. A real
`cfg-simplify` pair exercises a mutual recursion and independently replays
a wrong base-case value.

## Automatic typed source execution

The scalar expression projection has a separate automatic fallback: direct
execution of the Rust-exported typed SSA, including void/multiple returns,
aggregate arguments/results and acyclic helper calls. The checker reconstructs
the source model before checking; a changed cached body or signature cannot
certify itself. There is no reduced scalar tree to compare in this route. The
compiler parser/schema exporter and constructor renderer remain trusted.

The generated theorem quantifies every typed argument and arbitrary initial
journal, byte-memory contents, return data, caller environment and block context.
Initial memory is aligned and at most 64 KiB. `State.equivalent` requires two
successful interpreter results and compares all live boundary observations.
It is false for equal model errors. Work is bounded structurally over the
acyclic CFG/call graph; exhaustion cannot satisfy the theorem.

When neither side of an explicit-world pair reads `MSIZE` or touches a frame
slot (`frame_load`, `frame_store`), the theorem uses
`State.equivalentBelowFree` instead: a normal return's memory is compared only
below the free memory pointer (and always below `0x60`), with trailing zero
bytes ignored. Solidity guarantees nothing about memory at or above the free
memory pointer, and only `MSIZE` observes how far memory reaches, so such code
may leave that region and the memory size as it likes. Every other observation,
and every byte below the free memory pointer, is still compared. A pair in which
either side reads `MSIZE`, including through inline assembly, or touches a
frame slot keeps `State.equivalent`: frame slots sit at convention-defined
addresses (external scratch from `0x80`, where the free memory pointer begins)
that the free memory pointer does not cover.

The real storage, memory, multiple-return, aggregate and helper-call `egraph`
pairs in `examples/mir/universal-state/` pass this route. Their broken storage,
memory and return-value versions have kernel-checked, independently replayed
counterexamples. Concrete scenarios never establish a universal positive result.
Unproved pointer validity and erased-layout witnesses are not counterexamples.

The current sample, with the exact same 24 selected IDs, uses a 30-second budget:

| Contract | Captured checks | Selected | Verified | Unsupported |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 329 | 8 | 7 | 1 |
| OpenZeppelin ERC20Mock | 372 | 8 | 6 | 2 |
| Morpho Blue | 1,515 | 8 | 4 | 4 |

All ABI and creation/runtime bytecode fingerprints remain identical to the
earlier run, and capture remains bytecode-neutral. There are no counterexamples,
timeouts, inconclusive checks or errors. Five additional EVM checks use universal
terminal-region proofs: WETH block layout, ERC20Mock tail merge, loop layout and
block layout, and Morpho tail merge. All retain independent source-CFG
certificates. The ERC20Mock layout pair's custom-error path reads the caller and
consumes incoming stack words. Real layout and calldata CSE examples
are in `examples/evmir/caller-tail/` and `examples/evmir/calldata-prefix/`.
Broken caller and calldata reads are rejected by universal proofs and have
concrete counterexamples checked by both Lean and the independent Rust replay.
Morpho's `reorder-expressions` pair now verifies after a charged shared memory
store. The reduced real-pass example and an independently replayed wrong-offset
counterexample are in `examples/evmir/memory-prologue/`.

ERC20Mock's complete `burn` / `_update` `spell-width-tests` pair now also closes
with the same Lean heartbeat limit, over arbitrary caller state. Source tables
are shared, observations/finalization wait for completed execution, and generic
width predicates use the executor's canonical zero representation. Branch
splitting requires the proposition to be closed, rather than the continuation's
branches. No helper is replaced by an assumed effect summary. The reduced real
pair is in `examples/mir/erc20-width-guard/`; a smaller stateful pair and a broken
padding guard with kernel/native replay are in `examples/mir/width-guard/`.

WETH's complete `transferFrom` width-guard pair now verifies in about 1.2 seconds
through the compositional route described above. Its unchanged storage/hash/log
body is retained as exact effect requests instead of repeatedly evaluating that
body. The reduced real pair and independently replayed wrong-width fixture are
in `examples/mir/weth-width-guard/`.

Morpho's `peephole-early` swap cleanup around `LOG4` now verifies through the
effectful stack-prefix route above. Its decoder's `block-cse` pair also verifies
through all four early guards. WETH's `DOMAIN_SEPARATOR` SCCP pair verifies
through its allocating helper. Its post-precompile predicate peephole verifies
through the shared-prefix/suffix route. WETH's removal of its two unreferenced
token-transfer hooks now verifies through rooted function-table correspondence.
The allocation-coalescing constructor now discharges the conditional prefix
obligation above, including its explicit allocation-producer contract. This
does not establish that every caller satisfies the contract. The same sample
therefore verifies 17 of 24 recorded obligations; 7 remain unsupported, and
check identities and bytecode hashes are unchanged.

The ten-second control run verifies 16 checks, with 7 unsupported and the larger
MIR proof still timing out. It takes about 25 seconds at the larger budget. The
budget difference is explicit; this is not a seventeen-of-24 result at ten seconds.

A `universal-exact-scalar-island` certificate handles a scalar rewrite inside
an otherwise unchanged stateful block. It retains the independently exported
common prefix, complete suffix, terminal and physical successor. The kernel
checks their equality, the middle's stack behavior for every input and its exact
cost. `EVM.Suffix.scalar_contextual` lifts that proof through arbitrary shared
context executors, including prefix exits and gas-sensitive suffixes. Prefix
storage updates, logs and static guards are not discarded or replaced by
successful-access assumptions. The contexts' source/executor bindings remain
trusted; this is not a direct full-state importer certificate. Code-image
observers, external calls and Amsterdam two-resource gas remain excluded.
The real reduced `block-cse` example, malformed contexts and exact-gas boundary
tests are in `examples/evmir/interior-cse/` and `tests/test_interior.py`. Its
small wrong-store-address counterexample has kernel and independent Rust
evidence; native execution also checks the larger storage/log context and its
early failures. A hypothetical bad stack at an unknown entry still cannot be
reported as a reachable compiler counterexample.

The separate `universal-source-graph-identity` route covers exactly identical
independently exported reachable EVM graphs, including previously unmodeled
stateful operations. Kernel-checked data equality retains entry/node identities,
all operands and terminals, control edges and transfer stack-growth checks.
`EVM.SourceGraph.identity` proves equality for every initial state and every
execution bound under shared node handlers. Handlers may mutate state or fail;
stateful cycles do not acquire a termination or fixed-unrolling assumption.
No context read is replaced by zero. The Rust parser/CFG normalizer and raw
constructor binding remain trusted, and this is a structural certificate, not
an opcode-implementation, physical-gas or backend-layout proof. Code-image
observers and calls remain excluded. The fallback only handles unsupported
instructions; it cannot replace failed import certificates or counterexamples.
The real layout pair and a changed-store kernel/native witness are in
`examples/evmir/graph-identity/`. Tests also reject an unsafe jump-growth change
and demonstrate its possible overflow under an abstract handler, without
claiming that arbitrary handler state is reachable in the source module.

Reordered graphs have a separate `kernel-checked-schema-stack-layout` route.
`EVM.StackGraph.contextual` proves simulation under an explicit node mapping
and per-source-node height bounds, checked by the kernel with `decide +kernel`.
The entry bound is 1024, not a sampled frame height. Opcode inputs/outputs come
from the shared schema; the interpreter checks underflow and overflow and fixes
the resulting height. Handlers keep an arbitrary payload and may mutate it or
fail. Different zero/one-slot jump checks match only when the certificate proves
the source height at most 1023. Tests reject forged predecessor bounds and show
the overflowing abstract execution; they do not claim that execution is a
reachable whole-module counterexample.

This theorem holds for every initial height, live payload and execution bound,
including cyclic paths and early failures. It retains the source graphs rather
than deleting transfer checks. Parser/CFG normalization, schema data binding and
the concrete opcode-handler/height embedding remain trusted. Transfers are
unpriced: physical gas equality is not claimed. A raw dynamic `JUMP` is an
observed full-payload exit under a shared logical continuation; target resolution
and physical return-address correspondence are not established. Reports retain
these exit nodes. The real layout pair, changed-store kernel/native witness,
unsafe-growth and bytecode-neutrality tests are in
`examples/evmir/stack-layout/` and `tests/test_stack_layout.py`.

For terminal stack DCE, a lower-height invariant starts at physical
entry and follows successful transfers through the checked continuation
projection. Both branch edges constrain the floor. The kernel checks the
`POP` sequence and `STOP` at the original cut and proves the removed
instructions cannot underflow. The claim is local and unpriced, with
the code before the cut shared. The regression exercises two indirect
callers, including one that becomes too short and fails in raw-bytecode
replay.

The `--entry-trace` layout route starts with an empty stack at the first
physical block on each side. `ControlFlow.contextual_bounded` combines the
checked path projection with the stack simulation at that entry height.
Continuation provenance tracks logical return addresses through stack
operations. A stack-carried conditional jump requires a known local
destination and an ordinary condition. The projection consumes the address
before branching, checks both successors against the remaining stack, and
proves the same two-word admission check even at the 1024-word limit.
An indexed jump preceded by a literal PUSH retains the complete table in
the source export. Lean picks the indexed destination, proves that the
transfer preserves the incoming stack, and independently bounds the peak
on both entry graphs. This includes the pushed selector and scratch space
for the table expansion. The tests exercise real block layout, replay the
wrong table entry on assembled code, and reject a peak above 1024 words.
During byte emission, the indexed-table audit measures original block
label definitions in the byte stream. The independent Rust IR export reads
the ordered logical table before outlined stubs are appended. Lean binds
each logical target to its measured `JUMPDEST`, including repeated targets.
The label-definition and terminator marks from the emitter remain inputs to
this certificate. They are recorded separately from the relocation offsets
used to encode the table.

`EncodedTable.correspondence` checks every in-range selector, follows the
actual edges through packed code or outlined stubs, and lifts the transfer
to any live stack suffix with the exact static charge and stack peak.
Trailing program data cannot invalidate a target in the decoded prefix.
The mask route derives the bound from an encoded `PUSH` and `AND` and
checks their costs and literal against the logical producer. Raw replay
covers high-bit inputs, low gas, and changed entries and masks. The
compiler-bound regression checks an actual Solidity dense switch and a
corrupted table that sends a selector to a different valid block.

For a dense switch, the independent export recognizes the logical guard
and its bound. `IndexedGuard` checks the actual decoded branch against that
bound. Starting at the guard, its hit reaches the table with a proved
in-range selector. Its miss preserves the stack and reaches the fallthrough.
The taken path includes the emitted `JUMPDEST` charge between the guard and
the table. Raw replay checks the edges at their exact local gas thresholds,
including wrapped selectors and a changed range literal.

The optional entry certificate checks a closed set of decoded control
points. Its roots are physical entry, every guard miss, and every proved
table destination. Tables in the same image join the same certificate, so
a destination can lead to another checked table or back to the first one.
Outside a producer cut the graph follows both outcomes
of a conditional jump. A jump target may come from a known PUSH or PC
and can be carried through ADD or SUB of two known operands.
The kernel proves that interpreter continuations stay inside this set
until a producer is reached. The set excludes the table entry. This holds
for arbitrary live inputs, gas, world state, and child responses. The
proof binds a fall off the bytecode to an exact image without trailing
bytes. For an opaque suffix, all resumed PCs must stay in the checked
prefix.

The Solidity dense switch has an entry certificate. Replaying an invalid
function selector against a redirected ABI branch reaches the table
directly and changes a revert into success. The modified artifact has
only the local certificate. Unresolved computed jumps, routes into opaque
data, and oversized reachability checks also leave this scope local.
The decoder still excludes Amsterdam images with extended-stack
immediates, which must be distinguished from `JUMPDEST` bytes.

The computed-return regression puts a PC-relative continuation on the
stack before transferring to a helper. Changing the offset makes the
helper return past the selector guard and loses physical-entry coverage.
The independent Rust EVM reaches the invalid guard miss on the original
and completes on the changed image.

`SpilledReturn` separately certifies the bytecode MSTORE that records a
continuation, preservation across disjoint writes, and a metered
MLOAD–JUMP sequence. The jump must resolve to a real destination. The
composed prefix charges memory expansion and checks both paid and unpaid
balances. The regression assembles a supplied EVM IR spill and reload,
composes the actual `PUSH1` for the slot with the load and jump charges,
and replays an altered reload independently. The symbolic proof takes the
incoming stack and write footprint as explicit inputs. Checking the
stackifier's spill allocation and lifetimes is covered for the fixed-frame
schedule in [the compiler-emitted spill proof](#compiler-emitted-spill-layout-and-internal-return).

The normalized graph keeps the largest temporary stack
requirement along each chain of jumps and checks that changed requirements
are safe on every reachable path. The proof shares immutable slots and
supported interaction replies. For recognized constructor reads it also
checks the assembled data suffix and uses common appended arguments.
Physical transfer charges remain outside the proof.

When a complete entry graph exceeds the pairing budget, `--region` with
`--entry-stack` runs the layout check on the selected region. Both
physical entry graphs independently establish its height bound and the
positions of any inherited return labels. The region compares equal
live-in ordinary state, and a return exposes the inherited continuation
slot and remaining stack.

The serial rechecks verified all 70 previously unsupported frozen
`block-layout` captures. They covered layout from physical entry,
stack-carried branches and regions with checked caller bounds. The final
two captures reach the same Morpho dispatcher branch and share a proof of
15,954 matched actions from physical entry. The three contracts' ABI and
creation and runtime bytecode matched the frozen compiler outputs.

For EQ/SUB inversions, `EVM.BranchLayout` checks the exact comparison and
branch against the independently exported graph. The branch must consume
the comparison result and have no other incoming edge or entry. The
word-level theorem checks both transfer directions, the live stack and
stack failure for all inputs. The projected graphs then check the matched
paths, including the stack requirements of their relocated jump chains.

Large entry graphs check each continuation or control-flow row against its
expected result in small kernel-checked ranges. The row lemmas assemble
those results into the same projection checked for small graphs. Each
large proof stage compiles in its own Lean process and imports the
previously checked declarations.

## First lowered MIR to emitted bytecode

`SolarTV.AbiBytecode.abi_to_bytecode` starts at the argument-free
`Entry` dispatcher immediately after `lower-evm-shaped` and compares its
direct MIR execution with the 53-byte Cancun runtime emitted at `-Ogas`.
The proof quantifies over calldata, call value, the initial journal, and
every frame gas budget. Execution starts at PC zero with empty stack,
private memory, and returndata. The theorem compares the terminal status,
returned or reverted bytes, final journal, and exact remaining gas.
Interpreter work fuel is separate from frame gas.

The MIR dispatcher and its tail-called `echo(bool,uint256)` body determine
the funded outcome. The bytecode proof checks the decoded instructions,
stack updates, jump destinations, memory expansion, and charge at each
step. It applies the resulting path debit to the unpriced MIR outcome.
Below that debit the bytecode exhausts gas, produces no data, and restores
the initial journal. A funded revert also restores the journal and keeps
any unspent gas. Success returns the entire second ABI word and finalizes
the journal.

| Condition in dispatch order | Minimum frame gas | Funded outcome |
| --- | ---: | --- |
| Nonzero call value | 20 | Empty revert |
| Selector mismatch | 53 | Empty revert |
| Short calldata or noncanonical boolean | 89 | Empty revert |
| Canonical false | 111 | Empty revert |
| Canonical true | 125 | Return the second ABI word |

The driver compiles the fixture with and without capture and checks that
the ABI and creation and runtime bytecode agree. It independently parses
the first lowered MIR and generates a Lean theorem binding the captured
function table, dispatcher ID, and emitted bytes by kernel equality. It
also binds the 18 opcode rows used by the proof to the Cancun opcode
catalog. The generated theorem uses `propext`, `Classical.choice`, and
`Quot.sound`. The compiler capture and the Rust MIR parser, typed exporter,
and opcode catalog supply the inputs to that theorem.

The independent Rust MIR interpreter confirms six zero-value inputs.
The separately implemented Rust EVM confirms the same funded outcomes
and journal observations at the minimum and seven gas above it. It
also confirms out-of-gas one unit below each minimum, for 18 bytecode
replays total. The nonzero-value guard is checked in Lean. Creation
bytecode is compared for capture neutrality.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_abi_bytecode.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-abi-entry-proof
```

The driver saves the generated Lean theorem, replay observations, and
compiler, replayer, source, MIR, creation, and runtime fingerprints in the
output directory. The pinned compiler identifies itself as
`0.8.36+commit.f1707e10.solar.0.3.0-dev`. The lowered MIR SHA-256 is
`21188e3dccf3145f1d80251fad8da1ea0fa5dea2874907df0a22373dd35afb65`.
The emitted runtime SHA-256 is
`b9aaaf38441c3c4a82a8c9e32a0b0fdac4ba95c9808e9d052470afacf2ef7aa9`.

This supplies one concrete backend theorem for the interface proposed in
[`solar#2666`](https://github.com/paradigmxyz/solar/pull/2666).
Using it there requires relating the Solar TV MIR and bytecode semantics
to the corresponding `solidity-lean` and EthLib definitions. General
backend coverage, source-specification proofs, and transaction-level gas
and settlement are separate proof obligations.

## Compiler-emitted spill layout and internal return

The `Wide` Solidity fixture has two public functions with 17 word
arguments. At `-Onone` on Cancun, both enter the same scheduled body
for `h` and `z`. The compiler emits real argument and return-address
spills. The certificate uses the first lowered MIR capture and the exact
550-byte runtime from that compilation.

`WideMIR.helperPlacement` checks that the direct MIR interpreter's
returned word is the same value that the emitted schedule places above
the original caller stack word. All 17 arguments and the caller stack word
are symbolic. `EntryF.entryThroughReturn` and `EntryG.entryThroughReturn`
also check the physical ABI entry under the selected function's selector,
zero call value, and a calldata size word of at least 548 bytes. They
establish the caller's argument order, the correct continuation literal,
and the complete helper path to the resumed PC.

The kernel checks the decoded instructions, physical stack motions,
active-memory expansion, and each opcode debit. All 21 assigned slots are
distinct, aligned, and contained in the fixed byte interval `[704, 1376)`.
The first store saves the continuation at `0x540`. The load proofs derive
each reloaded word from its preceding store and check disjointness against
the intervening writes. In particular, the continuation reaches the
final `JUMP` after the intervening argument stores and arithmetic, and
the target is an actual decoded `JUMPDEST`.

| Cut | Metered steps from entry | Frame gas to reach cut |
| --- | ---: | ---: |
| Shared helper, measured from its entry | 229 | 856 |
| `f` continuation at PC 457 | 290 | 1,053 |
| `g` continuation at PC 540 | 287 | 1,042 |

The independent Rust MIR and bytecode interpreters agree on the helper
result. The EVM replay checks both incoming stacks, the live return slot,
the resumed stacks, and the final ABI results. It reaches each continuation
with zero remaining gas at its exact cutoff and exhausts one gas below.
Changing the load at PC 338 from address `0x540` to `0x520` selects a
data spill and invalidates the return proposal. On the replay input,
that word is zero and the changed runtime stops with an exception.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --project solar-tv python \
  solar-tv/tools/check_spill_layout.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-spill-layout-proof
```

The driver compares the ABI, creation bytecode and runtime bytecode with
and without capture. It saves the generated Lean files, input and image
fingerprints, and replay observations. The Rust MIR parser and opcode
catalog supply the imported definitions. The Lean proof covers this
fixed-frame schedule and its two callers through the resumed PCs.

### Spilled return across a control-flow join

`WideJoin` spills its return address to `0x540` before branching on
the first argument. Both predecessors write their selected value to
`0x320` and reach PC 136. Lean checks the two prefixes under
complementary guards and derives the same live return word at the
join. The shared suffix takes the selected value symbolically. It
checks each intervening write for disjointness from the reloaded slot
and jumps to the decoded continuation at PC 454. It costs 676 gas
across 213 instructions on both paths.

`JoinMIR.abiPlacement` binds the resumed stack to the result of
interpreting the helper in the first lowered MIR capture for the ABI
words. The entry theorem assumes the function selector, zero call
value, and a complete 548-byte ABI head. It checks exact debit to the
continuation and root rollback below that debit, with enough
interpreter work fuel. The proof uses the imported MIR and Cancun
opcode definitions and the actual emitted runtime. It covers a fixed
frame and one acyclic join. General heap placement, slot reuse across
arbitrary joins, recursive frames, and unknown writes remain open.

Independent Rust replay checks the lowered MIR result, both
predecessor paths, the live slot at the join and reload, and the
resumed stack. It also checks the final ABI result, exact admission
to the continuation and exhaustion one gas below. Recompiling with
capture enabled reproduces the ABI and creation and runtime bytecode.

| First argument | Gas to join | Gas to continuation |
| --- | ---: | ---: |
| Zero | 394 | 1,070 |
| Nonzero | 382 | 1,058 |

`SpillBackend.backend` extends the same symbolic paths through the emitted
caller continuation and final ABI return. Lean checks the resumed stack,
active memory length, and scratch write at byte offset zero. The direct
MIR proof starts at the first lowered dispatcher and follows both helper
branches through their callers to the published word. It preserves the
entire entry journal up to normal success finalization. The assumptions
are zero call value, the `0xd28fd5c4` selector and a calldata size word of
at least 548. The 17 argument words, journal and starting gas are symbolic.

`BackendEntry.composeAfterPrefix` joins the spill certificate and checked
terminal path. The final suffix spends 17 gas from either return cut.
The theorem restores the starting journal on OOG, and a gas balance of
1,087 or 1,075 respectively funds the two complete paths. The generator
records the first lowered MIR and emitted runtime fingerprints. Pinned
Rust confirms both direct MIR entries and all six runtime runs one gas
below, at, and seven gas above the thresholds.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_spill_join.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-spill-join-proof
```

The `target/tv-spill-join-proof/report.json` receipt records the
compiler, replay, MIR, and bytecode fingerprints. Its SHA-256 is
`e5c61b63f65e96856b5c73a89a70b34f773f649f6865bf483c8c54ca48f77733`.
All four theorem reports list only `propext`, `Classical.choice`, and
`Quot.sound`.

### Inferred physical frame layout

The bytecode graph can infer word spills and active memory size together
with stack words. A known-address MSTORE invalidates every overlapping
word fact, even when its stored value is unknown. MLOAD recovers a known
word and accounts for expansion. Unclassified memory effects discard
the memory facts. At a join the worklist can propose one invariant per
PC, retaining facts common to every checked incoming edge. Lean checks
the proposed roots, successor coverage, and each weakening against the
interpreter, including edges back to an existing point.

The `WideJoin` graph starting at PC zero now infers the return slot and
active extent at PC 136. At the physical `JUMP` at PC 453 it derives
the spilled word in the top stack position. This certificate uses the
same emitted bytes as the earlier MIR correspondence. Its path follows
decoded control flow and does not require a supplied sequence of byte
offsets or layout annotations.

On `HeapJoin`, both incoming paths preserve an active 96-byte frame
with the FMP at 160. The inferred facts establish the MIR heap contract
for the checked 64-byte allocation. Lean proves that the zeroed MIR
allocation reserves at 160, bumps the FMP to 224 and clears the
reserved range. At the emitted FMP write, the graph establishes the
same base on the stack and the updated FMP in memory. Independent Rust
replay checks both paths, the physical zeroing and the final ABI result,
and replays the first lowered MIR with the initial heap produced by
the actual bytecode initialization.

Exact stack operands can resolve jump targets through addition,
subtraction, multiplication, bitwise operations and shifts. With
tracked placement and a complete byte image, an unknown target can
instead range over all decoded `JUMPDEST`s. The closure theorem then
checks every possible successful continuation. For a prefix with
opaque trailing bytes an unknown target remains unsupported. Rust
replay exercises both targets of a calldata-dependent jump. Lean
checks both destination facts, rejects the opaque-prefix analysis, and
checks invalidation by a store that partially overlaps two prior slots.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_frame_layout.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-frame-layout-proof
```

The `target/tv-frame-layout-proof/report.json` receipt has SHA-256
`fea78b284c67f5c43c0d7b0b2a0b38625fa9a945e7821b1528aee7d5223eb950`.
The graph theorems cover the reached cuts from the explicit entry facts.

### Symbolic allocations and recursive continuations

`SymbolicHeap` checks the emitted allocation window beginning at PC 98.
The proof quantifies over the live cursor, the requested extent, and the
incoming byte memory. The window checks the wraparound and uint64 guards
and reaches the overflow target at PC 189 or the allocated result at PC 131.
The funded path publishes the new cursor, clears the reserved interval by
copying past the end of calldata, and retains the old cursor on the stack.
Each debit includes the modeled memory expansion and copy cost. The
`lower-alloc` input and first lowered MIR capture supply the typed allocation
and clear instructions. Lean binds those operations to their captured blocks
and checks their local effects against the same byte memory. The entry facts
at the allocation cut supply the operands, live cursor and active memory.
Successful expansion is within the byte-memory model's 4 MiB limit.

The write-footprint lemma keeps an active spill only if its full 32-byte
range is disjoint from a proved write window. The destination, length and
payload can vary within the window. The allocation regression keeps words
on both sides of a symbolic clear and drops a word the clear may overlap.
The physical graph still forgets facts when it has no write bound.

`RecursiveSpill` reuses two fixed slots across activations. The emitted
save at PC 582 reads the caller's live value and return address and
places them above its protected stack suffix. Lean checks the relative
stack heights of the compiled base, recursive call and return sequences.
Induction over well-bracketed executions of those decoded sequences
preserves the caller's suffix at every depth. The continuation at PC 664
restores both slots from that suffix for arbitrary child byte memory.
The checked restore and physical return compose with a metered child
path. The stack capacity and active-memory assumptions are explicit.

The indirect return at PC 683 binds PC 560 to the ABI caller and PC 664
to the recursive caller in the first lowered MIR. Lean checks the decoded
return keys, the two source call sites and their result bindings, and the
MIR interpreter's typed return transition into each caller's locals.
The generic coverage checker requires a binding for every possible valid
target of a checked physical cut. An unknown word in a complete image
ranges over all its decoded `JUMPDEST`s. The computed-jump regression
rejects omitting either destination. The proofs take the live MIR-to-stack
relation at each cut as an explicit obligation. They use the imported MIR
and Cancun opcode schema, and the kernel checks the proposed paths and
their layout facts. Other artifacts still need their own cut and route
relations before these lemmas can certify them.

Independent Rust replay matches first lowered MIR and runtime output for
four in-range allocation inputs and an overflow that reverts with panic
`0x41`. For each in-range input, the measured budget reaches PC 131 with
zero gas left and one gas less exhausts before that cut. Recursive replay
matches MIR at depths 0, 1, 4 and 12 and matches the full helper PC sequence
for each depth. Redirecting the outer return to the decoded revert label
at PC 684 reverts in Rust, and that label has no MIR binding. For both
Solidity fixtures, capturing leaves ABI, creation and runtime output equal.

```sh
pin=target/tv-pinned-corpus.wa91PI
export PYTHONPATH=solar-tv LEAN_NUM_THREADS=1
uv run --locked --all-packages python solar-tv/tools/check_symbolic_placement.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-item2-symbolic-heap
uv run --locked --all-packages python solar-tv/tools/check_recursive_placement.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-item2-recursive-check
```

The two reports include the compiler, replay, bytecode and MIR fingerprints
and the theorems' axiom reports. Their respective SHA-256 fingerprints are
`f3600dc27b802c55268447355c8971229090f6adaebe8010120752b59dcdd8bf` and
`489e9a7e58819f0df5b06ecc7b5fc310573374d17f460c34a8b7134e065ab09a`.

### Internal call placement

`check_internal_call_layout.py` compiles the lowered `dispatch-recursive.mir`
fixture and checks the emitted Cancun runtime against an independently decoded
MIR table. The kernel checks the caller's argument projection, the two
dispatcher routes, the helper return windows, and the publication of two
symbolic return words. The caller keeps the first word on the stack and reads
the second through the pointer published at `0x20`. At the symbolic cut
with empty incoming memory, the MIR transition resumes the captured caller
and writes the same byte memory as the decoded physical publication window.

The entry certificates compare observable MIR and bytecode outcomes for every
starting gas budget at four fixed inputs. Rust checks each threshold and the
two physical call cuts. Changing the emitted store from `0x100` to `0x120`
changes the EVM return data in Rust and fails equality with the MIR result in
Lean. The MIR interpreters use explicit logical buffer placements for the
two inner helpers, whose extra return words stay on the stack in the emitted
runtime.

The recursive spill driver also checks the current 696-byte layout of
`RecursiveSpill`. The save and restore starts move to PCs 590 and 672, the
two continuations are PCs 568 and 672, and the derived child stack suffix
is unchanged. Rust replay matches both model output and the decoded helper
sequence at depths 0, 1, 4 and 12. Redirecting the encoded return to PC 692
reverts, and Lean checks that PC 692 has no MIR route. The driver proposes
cut locations for each of its two fixture layouts and checks those
proposals against exact bytecode and captured MIR.

### Instruction-derived call placement

`CallPlacement.lean` carries literal words and names for symbolic MIR
operands through decoded instruction paths. The argument projection derives
stack or active-memory locations in operand order. Spill lifetimes follow
the instruction's byte footprint. A known word store invalidates overlapping
slots, including unaligned overlaps, and creates a fact for the new slot
when its value is known. A dynamic address or an unclassified memory write
discards the affected analysis facts conservatively. The stack-height
check preserves the suspended caller suffix at each step. The jump theorem
binds the reached target to the word at the top of the stack, including a
word recovered by a checked spill load.

The result projection accepts a direct stack result or the memory-buffer
convention with the first leaf on the stack. In the buffered case Lean
derives the base from the word at byte 32 and checks each extra leaf at the
MIR's 256-bit address for that leaf. The typed bridge flattens products
and slices in declared order, checks arity, and reads narrow words and
pointer leaves through the MIR model. The theorem takes the reached path,
its initial ownership extent, and the MIR word correspondence at the cut
as premises. The discovered-path checker below derives the physical path
coverage and proves disjoint dynamic-write footprints.

The `multiple-sites.mir` regression checks two call transfers at PCs 17 and
89 to the same body at PC 22, with opposite four-operand orders. Lean
checks the return continuations at PCs 24 and 94 and the four logical
words after publication at PCs 46 and 116 for arbitrary input words at the
cuts. It also checks equality with the independently decoded typed MIR.
The ABI, creation bytecode, and runtime bytecode are identical with and
without capture. Pinned Rust
replays the two complete entries from original MIR and emitted runtime
and confirms the intermediate stacks, buffer writes, and returned bytes.
The kernel rejects reversed result names at both cuts and a one-byte
shift of the store address pushed at PC 26. Rust confirms that the shifted
store changes the returned bytes. The positive theorems use only `propext`,
`Classical.choice`, and `Quot.sound`.

The compiler and replay SHA-256 fingerprints are
`64db9d44fb53d2df33f03346a1a1188268ca948b44cc1efb364e3fc990984046` and
`da538249eb4abd0ec2625825b10e241052d64b27485e43fddbee459599db6a69`.
The lowered source and runtime SHA-256 fingerprints are
`b255ba63ac2545c84052c47880862a13cc13f9fedc2dc50cb6a6665fedb9e441` and
`e4041c86ed6cf359b07e861fde804c4a877e50f4a3556cc532bd67bc83c4b579`.

### Discovered call paths and dynamic spill aliases

`CallDiscovery.lean` explores decoded bytecode from PC zero. A successful
proposal contains the root and every successor of its points.
The kernel checks closure independently of the worklist, including
backedges. Unresolved targets contribute every decoded `JUMPDEST`, and
conditional jumps contribute both branch arms. The reachability theorem
covers all successful same-frame instruction paths and preserves the
suspended stack suffix at each edge. The recognizer locates transfers
encoded as a continuation push, a callee push, and a jump. Placement
facts at the callee retain the carried continuation, and the checker
follows later computed or spill-reloaded jumps through normal transfer
rules. Return cuts can then check every incoming state at their
discovered PCs.

The caller supplies the binding from immediate calldata offsets to MIR
word names and any unsigned bounds used by the analysis. The proof
maintains those names through stack moves, loads and affine address
arithmetic. For `MSTORE`, `MSTORE8` and `MCOPY`, it checks the full
destination footprint against each live spill. A bounded affine
address contributes a range only when addition cannot wrap. A copy
with a proved zero width preserves the spill map for an arbitrary
destination. The copy proof follows the interpreter's two expansions and
snapshot read, including overlapping copy source and destination. An
unproved footprint or a potentially overlapping write discards the
affected facts. The current checker tracks spills at fixed byte slots,
uses a finite exact-state search, and checks positions inside a single
EVM frame. The rank-based proof below handles recursive internal calls
with a supplied cut relation. Inferring that relation automatically and
composition with external frame transitions remain open.

In the emitted Cancun `aliased-sites.mir` regression, the graph contains
138 points. It finds calls at PCs 49 and 120 to the same callee at PC 54,
with returns to PCs 56 and 125 in the two respective operand orders.
Lean checks the resumed words for every admitted symbolic input that
reaches those cuts. Pinned Rust independently checks the original MIR
and exact emitted bytes at the two range endpoints and at the
zero-length copy case. Three overlapping-write controls keep the
physical graph closed and lose the placement certificate. The Rust
results confirm the changed word after each overlapping store or copy.
A separate checked backedge graph repeats three points, and Rust confirms
out-of-gas at the selected budget. Capture preserves the ABI and both
creation and runtime bytes. The checked placement theorem uses
`propext`, `Classical.choice`, and `Quot.sound`.

The source and runtime SHA-256 fingerprints for `aliased-sites.mir` are
`ae4d006814619d7a3d04e8fb5753fc4e9814d6fba70f9afd7e3a6622dad2a6f2` and
`b4db3a5bafa9a56045e7b527eb379efc30a6f589ce5401ba13bd50f150d1e13d`.
The compiler and replay fingerprints match the preceding placement run.

### Cross-frame proofs for changing internal calls

`InternalCallComposition.lean` joins paired cuts in the direct MIR
interpreter and the metered bytecode interpreter. A cut carries the full
MIR machine, including its saved continuations, and the physical frame.
Each segment checks the ordinary transitions between its endpoints and
shares the MIR journal with the physical interpreter at both endpoints.
Joining segments adds MIR work, physical instruction count and gas.

A recursive contract specifies the entry and return cuts, their costs,
and a natural-number rank on activations. The checked body can call any
smaller activation. Its continuation starts at the callee's exact return
cut. Strong induction gives the paired physical and MIR paths even when
the current arguments and suspended stack differ at every depth. The
contract can index different functions and a body can sequence multiple
calls. For a guarded direct self-call, the driver finds the caller and
callee cuts and proposes the guarded rank from the imported MIR. Lean
checks the actual guard, its recursive predecessor, the decrement, and
the recursive call operands. A call under `n != 0` with argument `n - 1`
strictly decreases the unsigned rank. Inferring a cut relation and rank
for other recursion shapes remains open.

The `ChangingRecursion` regression sends `n-1` to the recursive helper
and adds the suspended caller's `n` after the child returns. The proof
follows the emitted Cancun jumps and stack permutations, preserving the
caller suffix and restoring the typed result in the correct MIR local.
It starts the runtime from PC zero and covers every calldata word from
0 through 126, all starting gas budgets, and arbitrary starting journals.
With the declared MIR depth limit of 128, the root uses `10 + 8*n` MIR
work and `20 + 17*n` physical instructions. At `69 + 62*n` gas or above it
returns the word computed by MIR. Below that threshold it exhausts gas
and restores the entry journal. The compiler image and independent MIR
decoding are checked against the supplied artifact.

Pinned Rust replays the original MIR and exact emitted bytecode at depths
0, 1, 4, 12, 64 and 126. For each depth it checks one gas below the
threshold, the threshold itself, and 17 gas above it. It also matches the
decoded PC sequence and final return stack at the first five depths. The
pinned probe caps its PC sequence at 2,048 instructions, so depth 126 has
terminal replay only. Changing the recursive continuation from PC 35 to
PC 18 fails the expected continuation check in Lean. Rust returns 7
instead of 10 at depth two. Capture leaves the ABI and both bytecode
images identical.

The Lean 4.34.1 certificate uses `propext`, `Classical.choice`, and
`Quot.sound`. The compiler and Rust 1.100 replay fingerprints match the
previous placement run. The report in
`target/tv-recursive-calls-final/report.json` includes the image, MIR and
proof fingerprints. Its SHA-256 is
`56a83b03f4251db48376058b236a6a0426cda4c4f3d5db0548ef48843db1f3c2`.

#### Fresh recursive captures

The rank-inference regression changes the raw MIR base result from 7 to
257, which moves both emitted continuations. The same driver finds the
new transfers and checks the symbolic theorem from runtime PC zero for
depths 0 through 126 and all starting gas budgets. At depth two the
computed result is 260. Redirecting the recursive return to the outer
continuation bypasses the addition and gives 257 in Rust.

The Solidity regression widens two literals, changing the emitted
layout. The driver derives the recursion branch at PC 185, spill slots
1824 and 1216, and outer and inner continuations at PCs 569 and 674.
The kernel checks the preserved stack suffix and the exact save and
restore windows. The two restored word ranges must be disjoint. The
child may overwrite both slots before the parent restores them from
its suspended stack. A separate graph check covers dynamic writes that
overlap a live word. [Dynamic spill aliases](#discovered-call-paths-and-dynamic-spill-aliases)

`SpilledABI.abiWithSpills` starts at the first lowered MIR dispatcher
and bytecode PC zero for the depth-two ABI input. It proves agreement
on the result at every starting gas budget and checks the same path's
ordered arguments, recursive guard values, spill saves, restores and
computed return targets. The rank sequence is `2, 1, 0`. The computed
transfers resume first at PC 674 and then at PC 569. The theorem uses the Cancun
model, concrete calldata, and the declared starting world. The separate
symbolic recursion theorem quantifies over the admitted depth and
journal domain of the raw MIR fixture. The spill theorem still needs
a symbolic ABI input relation to generalize to other depths.

Pinned Rust replays the Solidity helper at depths 0, 1, 4 and 12.
For the composed ABI path, it checks the depth-two result and the
boundary at 1,916 gas. At 1,915 gas the execution exhausts gas. At
1,916 or 1,933 gas the emitted code returns 1,076, matching MIR.
Changing the saved outer continuation to PC 694 makes Rust revert.
The ABI checker rejects that outcome against the unchanged MIR, and
Lean checks that the changed bytes also break the original ABI path's
stack or cut evidence. Capturing preserves the ABI, creation bytecode
and runtime bytecode in both fresh runs.

Lean 4.34.1 checked the three reports below. The ABI and ranked
composition theorems depend on `propext`, `Classical.choice` and
`Quot.sound`. The compiler binary SHA-256 is
`ce872f0809c59fa08554e8b2b97c1f3897c1ba0b481a67c9df8c5f47edb06f48`.
The pinned Rust 1.100 replay SHA-256 is
`e6c90a2f73d91585e9a384b96cbf618f4f875b34f408929bfb95ed792c143973`.

| Report under `target/tv-m3-composition.ytR3ji` | SHA-256 |
| --- | --- |
| `recursion-final/report.json` | `6a49bfed4b454b5a3f11ed90a9b9a0be2e881ff621c2b29326046506ad86e2bb` |
| `spill-final/report.json` | `1a2892f1d10b90bdf190a680f88a33779971b0d39bc507333d8951a8870fe2ac` |
| `aliases/report.json` | `3a83c6eeaf97ec52b13a4a79c3b425092121aa5846d4c6ba79d8934e647a04c2` |

### Generated ABI-to-bytecode certificates

`check_backend_entry.py` builds a certificate for a supplied ABI input from a
fresh compiler capture. It starts the direct MIR interpreter at the first
lowered dispatcher and the bytecode interpreter at PC zero with an empty
physical frame. Execution determines the outcomes, calldata reads, helper PCs,
jump targets, and spill slots. The driver checks that enabling capture preserves
the ABI and both creation and runtime bytecode.

The physical execution proposes short instruction segments with complete
boundary frames. The kernel checks each segment against the emitted bytes and
joins them at equal stacks, byte memory, PCs, returndata, and journals. The
generated cuts expose actual jump destinations, stack words, memory extents and
the words read or written at concrete addresses. The MIR entry starts with
empty memory or the standard free-memory pointer value of 128 at address 64
in a 96-byte memory image. The latter requires the bytecode to establish the
same bootstrap shape with an aligned physical floor at least 128. This admits
a higher physical floor for backend-private reservation. The checker declines
other initializations.

The kernel checks equality with the actual MIR result on the funded path.
`BackendEntry.compose` then proves agreement for every starting execution-gas
balance and arbitrary extra physical work fuel. It includes exact remaining
gas, the published bytes, and the journal. OOG below the certified boundary
restores the input journal and produces empty data. The theorem obtains gas
charges from the bytecode model and uses the MIR interpreter for the outcome,
bytes and journal. Runtime compilation, the typed MIR exporter, and the opcode
catalog still supply the inputs. The kernel checks the proposed boundaries,
cuts and charges independently of the program that proposed them.

The pinned Cancun run used compiler `0.8.36+commit.f1707e10.solar.0.3.0-dev`
and its pinned Rust replay binary. Each case has a kernel certificate, a
direct Rust MIR replay, and raw runtime replays one gas below, at, and 17 gas
above the required budget. The exact gas thresholds are as follows.

| Emitted contract | ABI inputs | Required frame gas |
| --- | --- | --- |
| `Entry` | Empty calldata, short calldata, noncanonical bool, false, true, true with trailing data | 53, 89, 89, 111, 125, 125 |
| `WideJoin` | Both branches, with first word 0 or 9 and remaining words 1 through 16 | 1,087, 1,075 |
| `HeapJoin` | Both flags with payload 101 | 449, 453 |
| `RecursiveSpill` | Depths 0, 1, 2 with remaining words 1 through 16 | 1,265, 1,579, 1,893 |

The `WideJoin` certificates recover the word 454 at spill address 1344
and the jump to PC 454, with the resumed stack still carrying the helper's
word. `HeapJoin` checks both physical heap paths with the 128 bootstrap.
`RecursiveSpill` checks the 1856 physical floor and increasingly long
executions through the recursive helper, up to 546 instructions at depth 2.
Rust PC probes check distinct pre-states and first-visit transitions where
both sides of the cut can be replayed. The run confirms 444 such transitions
and all 39 gas-boundary replay results. The regression changes the funded
`Entry` exit from `RETURN` to `REVERT`. The generated checker rejects the
mismatch, and separate Lean and Rust runs confirm the changed status.

This certificate quantifies gas for each supplied calldata and initial journal.
Symbolic matching of arbitrary MIR live values with physical stack slots, heap
objects and recursive continuations remains a separate obligation. The
physical path checker declines gas-sensitive actions, account and storage
instructions, external calls, and Amsterdam. The proposal is bounded by 8,192
physical steps and a 30 million gas probe per instruction. Creation is covered
by the capture-neutrality check.

### Symbolic ABI paths and lowered pass chains

`check_symbolic_abi.py` checks five paths for `Entry` and six for
`Routes` with symbolic calldata, call value, starting journal and
available gas. Lean checks the emitted selector and value guards, short
heads, noncanonical bool and address words, stack operations, scratch
memory and terminal observations against the typed lowered MIR.

The generator links adjacent lowered MIR captures by identical text,
imports each stage independently and verifies its terminal observation.
It composes the bytecode theorem through `place-reads` and `dce` for
both contracts and also through `spell-width-tests` and
`evm-inst-schedule` for `Routes`. Rust confirms 15 direct executions
at each end of the MIR chains and 47 runtime runs. Changing the echo
RETURN to REVERT fails the MIR observation proof and changes the
independently replayed exit.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_symbolic_abi.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-symbolic-abi
```

### Symbolic memory backedge

`check_symbolic_loops.py` captures the Cancun `-Onone` runtime and first
lowered MIR of `MemoryLoop`. The proposed physical invariant at PC 8 has
the loop counter on the stack and the accumulator in the active 32-byte
scratch word. Lean checks the actual dispatcher, first store, loop guard,
MLOAD and MSTORE, increment, backedge and RETURN. The MIR invariant names
the matching live SSA values and scratch word after the header phi.

The induction uses the number of iterations remaining. A taken guard
proves the next counter cannot wrap, and accumulator additions use
256-bit wrapping arithmetic. The theorem starts at PC zero and the first
lowered MIR dispatcher. It quantifies over calldata, call value, the
initial journal and available gas, with physical work fuel at least the
number of checked instructions. It accounts for memory expansion on the
first write, charges each later iteration, returns the same bytes as MIR
when funded and restores the entry journal on exhaustion. A nonzero call
value follows the checked revert path.

The typed MIR export and pinned opcode catalog supply the definitions.
The loop certificate checks the proposed counter and scratch placement
for this layout. Pinned Rust replay matched six direct MIR runs and 18
bytecode runs at one gas below, at, and seven gas above each threshold.
The inputs include zero trips, distinct positive trip counts, wrapping
accumulation and a truncated second calldata word. Replacing the
accumulator ADD with SUB invalidates the backedge proposal and changes
the Rust result for three iterations from 21 to 7. Capture preserves
ABI, creation and runtime output.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_symbolic_loops.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-symbolic-memory-loop
```

### Symbolic storage backedge

`check_symbolic_storage_loop.py` checks the emitted Cancun `StorageLoop`
and first lowered MIR. The counter shares the same induction as the
memory loop. The storage relation carries the current and original
journals through each SLOAD and SSTORE. Lean checks the cold or warm
price, the write's signed refund, and the separate 2,301-gas SSTORE
admission threshold. Every paid backedge passes the updated journal
to the next iteration. The final SLOAD reads that journal and emits one
word through memory and RETURN.

The lowered MIR theorem carries the same storage, access warmth and
other journal fields with its original refund held fixed. The backend
theorem assigns the metered EVM refund to the successful MIR observation.
It quantifies over calldata, call value, initial journal and execution gas
for a non-static root with sufficient interpreter work. It checks the
nonpayable revert and restores the original journal when gas is short,
including when earlier iterations already wrote storage.

Pinned Rust matched five direct MIR executions and 15 runtime runs.
They include cold and warm accesses, slot creation, clearing, a dirty
slot and a warm no-op. The no-op charges 416 gas and requires 2,459.
On the dirty-slot run, the independent PC probe observes the first
SSTORE completing at the same budget that later exhausts and restores
the starting slot. Changing the SSTORE operand from slot 7 to 8 is
rejected by the invariant and preserves the old slot 7 value in Rust.
Capture reproduces the ABI and both bytecode artifacts.

```sh
pin=target/tv-pinned-corpus.wa91PI
PYTHONPATH=solar-tv LEAN_NUM_THREADS=1 uv run --locked --all-packages python \
  solar-tv/tools/check_symbolic_storage_loop.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" \
  --output target/tv-symbolic-storage-loop
```

## Remaining obligations

The empty-runtime branch of `lower-dispatch` now has a kernel-checked proof.
The source export supplies an empty set of callable routes. Both modules
keep their shared declarations, constructor root and retained functions.
The appended entry's resolved blocks must form a finite path of
instruction-free unconditional jumps to an empty revert. Lean proves that
the direct interpreter returns the implicit runtime's empty revert with
the original journal and byte memory for every argument-free frame in the
model's memory domain and every work bound at least as large as the path.
This proves the runtime boundary for modules without callable routes.
The routed-dispatch certificate compares the implicit ABI route selection
with the actual interpreter prefix. The kernel checks that an argument-free
wrapper starts with the original journal, byte memory, returndata and
execution state, or that dispatch terminates with the original journal and
empty revert data. Kernel-checked signature agreement preserves the prefix
when the prover sets aside bodies beyond the cut. The retained-function
proof also checks direct and tail-call targets after function ID renumbering.
This covers selector routing, short calldata, receive and fallback, and
nonpayable value guards for unmodified non-library wrappers.

For a hoisted ABI head-size check, selector-only routing is composed with
the original wrapper's actual guard. The source table is renumbered so both
wrapper runs use the same logical runtime return owner. Lean checks that
every source route has the same minimum and an empty reject block, and that
the resolved tables differ only in the first wrapper terminators. On a
short call the original wrapper reaches an empty revert in six MIR steps.
On an accepted call both wrappers reach the same continuation after four
steps, with equal memory, journal, locals, stack and return owner. These
paths hold for arbitrary extra MIR work fuel and symbolic calldata and call
value in the routing domain. The certificate ends at that continuation.
Library routing uses the independently exported route mutability and
deployment-address immutable. The kernel checks direct and delegated calls
for arbitrary 160-bit deployment and execution addresses. The runtime
binding supplies the deployment address without a constructor staging slot.
View routes retain the original frame, and library routes accept call value.

The debug certificate uses the revert-string mode from the compiler
invocation, or the explicit standalone `--debug-reverts` flag. It chooses
the failure reason from the original routes and checks the actual
dispatcher transitions, including the scratch writes. A separate byte
memory theorem proves that those reference writes produce the exact
`Error(string)` bytes for every initial scratch image. Debug ABI lowering
retains the wrapper head checks and their own messages, so the certificate
checks the retained wrappers at entry. Backend placement beyond the supplied
runtime immutable binding and physical gas remain open.

On targets without EVM shift opcodes, the routing proof runs the constant
selector shift in the semantic phase model. The certificate also proves
that division by `2^224` gives the same selector for arbitrary calldata.
The legacy regression checks the actual `lower-shifts` capture for that
divisor. The runtime phase still requires legal opcodes.

The phase-only form of `lower-evm-shaped` has a module identity certificate.
Both original modules pass phase validation and retain the same canonical
MIR after removal of the lowered phase marker. The kernel checks equality of
the independently exported function tables and their direct MIR executions
for every configuration, entry, frame and fuel bound. This uses the same
trusted parser/schema exporter and constructor renderer as type-table erasure.

For executable changes, the checker preserves module declarations, entry
bindings, and function interfaces under the pointer-to-word representation.
The kernel compares direct MIR outcomes over symbolic arguments and arbitrary
aligned byte memory for the admitted acyclic functions and their callers.
This checks cast erasure through memory accesses and validates a nonreturning
call reshaped into a tail call even when the result interfaces differ. The
interpreter checks the return owner's type when values actually return.
A separate local proof handles empty phi-edge forwarders. The kernel compares
the full resolved bodies to the split graph and proves that ordered switch
selection and simultaneous phi assignment preserve the original edge's frame
for every traversal, including backedges. Independent replay exercises a wrong
memory address, tail-call argument and phi input.

When both phases retain the block graph, the carrier certificate compares
the independently resolved bodies as ordered requests. The kernel checks
the copy substitutions and the active-alias invariant on every incoming
edge. Phi groups read the predecessor's values before writing their results,
and a write invalidates the aliases it would make stale. Induction covers
each logical block bound, including the state of an unfinished execution.
The carrier lemmas relate full-width casts to the identity word operation.
Every other request retains its operands, order, and result binding.

The abort-tail certificate requires a resultless direct call followed by
`invalid` or `stop` and an unchanged straight-line revert helper. Lean checks the
actual typed helper body, including its memory stores. The helper's execution
ignores both the saved caller stack and the return owner and cannot produce a
normal MIR return. The graph then checks that both phases invoke that helper
with the same arguments.

These certificates close the full `lower-evm-shaped` captures for the pinned
Solady WETH, OpenZeppelin ERC20Mock, and Morpho Blue cases. WETH's `GAS` remains
a request to the same effect handler on both sides. Deriving its reply from
emitted instruction costs, general recursive direct execution, and physical
stack layout remain separate obligations.

After rebasing onto `main`, the new frozen sample has a different selection of
24 obligations: its baseline verifies 15, with 9 unsupported and no timeouts or
counterexamples. This is a new compiler/capture fingerprint, not a regression
comparison with the earlier 17-of-24 sample above.

Rechecking those same frozen pairs at 30 seconds verifies **24 of 24**, with
no unsupported results, counterexamples, timeouts or errors. Morpho's `lower-alloc`
constructor first raised the count to 16; the OpenZeppelin ERC20Mock
`lower-alloc` constructor then raised it to 17, and WETH's `block-cse` window
raised it to 18. WETH's `block-layout` region then raised it to 19 through the
separately reported source-graph identity certificate. ERC20Mock's
`block-layout` region then raised it to 20 through the stack-layout simulation.
WETH's `lower-alloc` body raises it to 21 under the explicitly reported
fresh-heap placement/FMP producer condition. Morpho's unused type-table erasure
raises it to 22 through resolved module-data identity. The two
`lower-builtins` certificates described below close the sample.
The selected check identities and input hashes are identical. Fresh compilation
of the three inputs reproduces the saved ABI and creation/runtime bytecode.
The original capture compiler fingerprint is
`8a897a40c88678e68e53f3b08b0e86099d5190f94478681ceda9c68e3ef3ae37`
and independent replay is
`b3e69bf9df7c153571cb67cecc99249abcb8a75c4600d0f51bfcdcd4183e182d`.
The current validation compiler is
`3b234fd5cb924dc426bbc8048f0093a3f90cf9635090fff7b1b890a92216dc6e`
and the helper with structural module export is
`122a13e1e1891d513c3b8c351176888332e623b8e6465007755ee1da407f6f57`.
The original captures and check IDs are reused; plain ABI and bytecode outputs
from the new compiler match every saved contract fingerprint. Live audit and
capture bytecode neutrality also have end-to-end tests.

Morpho's `lower-alloc` constructor pair now verifies through the compositional
effect-tree route. The FMP request is defined as `MLOAD(64)` and its primitive
correspondence is kernel-proved in `MIR/Transforms/LowerAlloc.lean`, including
memory expansion and failures. Constructor base/end requests retain their
discriminator and arbitrary results; no layout, cursor, fresh memory or
successful access is supplied. Whole SSA projection and call expansion remain
trusted. This does not establish physical gas or backend-layout correspondence.
The reduced real pair, changed-slot counterexample with independent replay,
and constructor-range distinction tests are in `examples/mir/fmp-lowering/`
and `tests/test_fmp_lowering.py`.

ERC20Mock's constructor uses the conditional allocation-prefix bridge described
above. Its cyclic storage helpers and ordered call arguments remain identical.
The same pass also changes `load_storage_bytes`, which is outside the
constructor's reachable call graph and explicitly excluded from this
function-local claim. Reports retain the unchanged callee set and list that
unrelated changed body. Neither loops nor allocation preconditions are silently
assumed away.

WETH's unknown-height `block-cse` window uses the exact scalar-island
certificate. Its repeated nonzero constant push becomes `dup 1` before a log.
The complete shared prefix retains its storage updates, memory
work and static guard, including all early exits. Its gas-sensitive storage
sentries cannot be bypassed with a cheaper-prefix assumption. Shared context
executor bindings and logical relocation context remain explicit trust
boundaries; no physical code-placement or whole-pass claim follows.

WETH's `block-layout` region retains exactly the same independently exported
reachable graph, including its stateful reads/writes, context reads, log and
branch edges. The structural identity certificate preserves these nodes under
shared handlers without supplying a stack height or zero-valued context. This
does not establish opcode implementations or physical transfer prices; those
remain separate from source-graph equality.

ERC20Mock's `block-layout` region keeps every source operation and edge but
reorders node IDs and changes three temporary transfer checks. Their checked
source-height bounds are each 1021, so neither version can overflow at those
transfers. The kernel verifies the node mapping, local bound obligations and
simulation for every execution bound. Its region certificate ends at the
dynamic return with the full live payload.

The separate `--return-path=0x40c10f19` check extends the captured layout pair
from the ABI entry through the return of ERC20Mock's `mint`. Lean decodes the
caller PUSH and physical successors from both emitted byte images, checks
return-address stack roles and equates their funded path projections. A
segmented kernel trace and independent Rust replay agree on the live stack,
memory, returndata and final receipt for the explicit Cancun world. Lean also
equates the live journals at the continuation, with the two root code images
erased. Redirecting the caller's PUSH to the boolean return stub produces
32 bytes ending in `01` instead of empty returndata, while preserving the
mint's writes and log. The result is path-local. Alternate branches and
physical gas equivalence remain outside this certificate.

The symbolic `--mint-layout` certificate handles all five exits of the
selected mint entry in a writable Cancun frame. It checks every physical
instruction and its exact debit in both byte images. A checked instruction
also supplies its admission threshold, which can exceed its debit at SSTORE.
Induction gives the first unpaid instruction, full rollback, and the exact
funded result for every incoming gas balance. The two thresholds and costs
are compared over shared symbolic calldata, journal and access warmth.
The proof is a gas refinement. In the cold replay, the after image can mint
with 11 less gas. Minting zero tokens to a nonzero recipient can have the
same minimum in both images when the SSTORE sentry dominates.

`--burn-layout` uses the same certificate generator and storage model for
the other caller of this shared update path. Each byte image checks the
sender mapping key against the words actually stored before KECCAK256. The
proof partitions all incoming gas budgets for successful burns, nonpayable
calls, malformed calldata, the zero sender and insufficient sender balance.
The insufficient-balance path checks the exact custom error bytes. The
out-of-gas replay reaches the supply SSTORE after performing the sender
SSTORE. It checks the original balance and supply and an empty log list.

WETH's `name.body` now verifies through complete direct typed SSA execution,
including its initialized bytes, final FMP and returned pointer. The supplied
named heap floor must equal the live FMP, with an aligned, active cursor word
and a source reservation inside the 64 KiB work domain. The kernel proves the
reservation, explicit initialization and non-vacuity of admitted source
extents. A concrete disagreeing floor demonstrates why the condition cannot
be omitted. Proving that callers and actual backend placements establish this
condition remains separate work; this is not unrestricted caller-state or
physical-gas equivalence.

Morpho's `lower-structs` pair removes only `struct0` through `struct3` from the
presentation table. All 47 functions, including unreachable bodies, are
independently exported with resolved types. The kernel checks the complete
typed tables and retained text for equality. This is the structural certificate
described above, not a claim that every primitive operation or physical layout
has a proved interpreter embedding.

The final two frozen pairs are from `lower-builtins`. The validator imports
the actual typed MIR on both sides, checks the complete expansion and relevant
callee bodies, and applies the Lean proofs to the matched SSA.

- OpenZeppelin's `store_storage_bytes` verifies the whole write and its
  introduced clear helper. `MIR.LowerStorageBytes.store` composes header
  decoding, the checked extent and the two storage loops. The loop checks
  retain the actual phi inputs, wrapping slots, full-word order and masked
  tail. The certificate covers arbitrary headers and live object memory in
  the 64 KiB and 2,048-word work domain, with enough call depth for the
  clear helper. Malformed headers return `Panic(0x22)`, and length rounding
  overflow returns `Panic(0x41)`. Static writes fail and scratch effects on
  successful paths remain visible.
- Morpho's `safeTransferFrom` verifies CALL and its returndata allocation.
  `MIR.LowerReturndata.memoryObjectCall` preserves the message request, child
  outcome, returndata bytes, memory and return pointer. The typed check
  binds the GAS producer and retains the entire shared prefix, continuation
  and called helper. The frozen check uses the exact emitted CALL budget
  described below. The standalone MIR checker can also check this shape using
  a supplied budget when the final image is unavailable.

The frozen certificates cover these exact shapes. General loop invariants,
dynamic placement and whole-pipeline physical gas correspondence remain
outside the sample.

### Exact emitted CALL gas

The `call-budget` check captures the actual `lower-builtins` pair, scheduled
EVM IR and final runtime in one compilation of the pinned Morpho input. The
final bytecode is decoded from the emitted bytes, with each PUSH width and
resolved branch destination retained. The selected prefix must match the
scheduled helper's operands and ordered ABI writes. The byte decoder,
scheduled function binding and projection into priced events are trusted.
The kernel checks the imported trace against the independent price law.

Fixed work through GAS costs 142 in the scheduled IR and 148 in the emitted
bytecode. The final optimizer forms the selector with a short PUSH and SHL.
In both forms EXTCODESIZE costs 100 or 2,600, warms the token and selects the
no-code edge on an empty account. On the CALL edge, dynamic memory expansion
is the difference between the initial memory price and the price of the
highest touched word. The final footprint covers the entire 100-byte
payload. CALL adds a warm charge of 100 with zero value and zero output
bytes. If the starting gas cannot pay these charges, the prefix runs out of gas.

The kernel checks that the normalized guard and encoder instructions imported
from MIR are exactly those executed by `runMirPrefix`. The shared helper-entry
state fixes the typed arguments, environment, journal, active byte memory and
returndata. The guard warms the target on both sides. The scalar MIR encoder and
the projected bytecode stores write the same words in the same order, including
the overlapping selector and first argument. The resulting full memories agree,
including untouched bytes outside the object. This derives the warm journal,
memory extent, and 100-byte length word needed to price the call.

The imported write sequence also has a symbolic child-input theorem for
separate bounded MIR and machine arenas. Each arena may start with a
different free pointer and dirty contents. The selector and argument stores
cover every byte in the CALL payload, so both layouts pass the same bytes
for arbitrary sender, receiver and amount. This relates the child input.
The full ABI proof still needs a relation for the remaining live state and
the physical active-memory extent.

The earlier MIR GAS sample reaches the same EIP-150 cap as the emitted sample.
Both sides execute the same child code with that gas, environment, input
and journal. SUCCESS commits the child journal. REVERT restores the checkpoint
and preserves the returned bytes and unused gas. Exceptional halts clear the
buffer. The retained caller gas and unused child gas form the continuation's
budget.

The final continuation starts with the real CALL result on the decoded stack.
Its stack projection checks both operands of each resolved branch, the FMP
bump, the length store and the exact-length copy. The proof matches that
collector to the semantic and lowered MIR, including dirty padding, and
matches the physical signed length and boolean tests to the direct MIR
decoder. The common error handler produces the exact owning-frame revert
bytes. The cost ledger charges the selected path, copy words and memory
expansion. These are physical charges applied to the matched observation
because MIR instructions carry no opcode gas.

The certificate uses Cancun, a valid internal return address, seven extra
stack slots, a live FMP slot and word-aligned byte memory within the 64 KiB
model. It admits up to 30 million entry gas and requires known child code and
bounded returndata allocation. The prefix price model also checks no-code
transfer and insufficient gas before CALL.

The optimized EVM IR is matched against the runtime's opcode bytes and resolved
labels. The named dispatcher entries bind the five caller sites, including
the `supply` fallthrough and the two shared return destinations. The decoder
checks which stack words reach the ABI stores. The MIR importer checks the
void return or both inserts into the typed product in each caller, in both
snapshots. Three callers return the transferred amount as one word. Its
identity is checked on the MIR and bytecode call operands. The other word is
related at the shared live-in boundary.

After a helper success, the proof matches the caller's STOP or two ABI words
in order, charges the physical return block, and keeps the committed world.
A helper revert skips publication and uses the owning invocation's entry
journal with the exact revert bytes. Out-of-gas also rolls back. The theorem
starts at helper entry with related caller live-in values and the owning
checkpoint.

With `--check-caller-entry`, each emitted route from PC 0 to its named ABI
decoder is proved for arbitrary calldata with the matching selector and
length in the word domain, zero call value, arbitrary journal, and enough
gas to reach that decoder. The proof checks each actual opcode, PUSH
immediate and taken jump destination against the emitted image, and its
charge against the Cancun opcode table. Every step carries the world through
unchanged. From there a second symbolic segment checks the emitted length
and address guards, tuple stores and bytes-slice decoding for the canonical
ABI head offset. It derives the physical stack, active memory, and residual
gas for arbitrary valid head words and callback bytes. The same checked
debits prove that every smaller gas allowance stops at the first unpaid
instruction, with empty returndata and the entry journal restored.
Aligned word-store lemmas relate the physical memory to the MIR entry frame.
The MIR ABI model separately relates the typed arguments to the canonical
encoding.

For Supply, Repay, SupplyCollateral and Liquidate the symbolic physical
prefix continues through the first market storage read. It checks the
`MarketParams` hash, both mapping scratch stores, the derived storage
key, and the loaded word for an arbitrary journal. The corresponding
typed MIR prefixes run from canonical ABI decoding through the actual
load on both sides of the rewrite and agree on the value, memory and
journal. The physical proof checks the Cancun warm or cold charge and
the slot-warming update. An underpaid read halts without warming the
slot. Rust replay varies the market input, storage value and warmth and
checks the exact gas boundary.

The market guard certificate continues from that read through the emitted
mask, stack shuffles and branch, with the exact stack and gas at either
successor. Both MIR versions continue from their checked SSA frame and
branch on the same low 128 bits. The metered prefix composes with dispatch,
decoding and the price of the first storage read. This proves rollback for
every budget below the guard successor, even if the slot had already been
warmed. For a missing market, the proof continues through the shared error
encoder and proves the exact `Error("market not created")` bytes, remaining gas,
and rollback. Independent replay checks both gas outcomes with a cold and warm
slot, and tests a nonzero high half with a zero low half.

FlashLoan's zero-assets branch is checked from ABI entry through its REVERT.
The certificate includes the memory expansion for the error payload and
proves the funded receipt or out-of-gas rollback for any incoming balance.
Independent replay checks the threshold and surplus gas.

SupplyCollateral carries this symbolic certificate through the first
position update for canonical calldata, a created market, a nonzero
amount and owner, and a collateral sum that fits in 128 bits. The emitted
path checks both nested mapping hashes, the original and current slot
values used for pricing, the SSTORE gas sentry, the signed refund, and the
exact post-store stack and memory. Both captured MIR bodies execute the
narrowing call and checked packed update and agree with the physical
memory and journal aside from the EVM's metering refund. Rust replay
checks cold and warm reads, fresh and nonzero slots, overflow, and a
one-gas-short store. It also checks the actual callback's forwarded gas
and that a reverted callback restores the position and discards the log.
For empty callback data, the symbolic certificate continues through LOG4,
the callback branch and the final stack setup to the transferFrom entry.
Both captured MIR bodies reach the same helper call with the same arguments,
memory, and journal aside from the EVM metering refund. The linked proof
derives the exact entry gas from the fork prices, incoming journal, and
emitted schedule for arbitrary admitted ABI words. Independent replay
reaches the helper at zero remaining gas and fails one unit below that
threshold, restoring the position and discarding the log.

`MorphoCallContext.lean` checks the full captured MIR tables in one proof
for all five callers. Each unchanged body is equal and every replacement
retains its call signature and return-buffer identity. The shared
interpreter runs to the first replacement or a terminal result, carrying
the complete machine and residual work fuel. The composition theorem
has an explicit obligation at that cut. Checked local segments can
resume each side at its own residual work fuel. The capture identifies
`safeTransferFrom`, `safeTransfer`, and `setAuthorizationWithSig` as the
replacement bodies. The `safeTransfer` CALL and returndata expansion has
a separate local certificate with a shared incoming budget.

The `setAuthorizationWithSig` certificate checks the two expansions in the
actual MIR pair. Its packed object proof preserves the length word, the
overlapping payload stores, dirty tail bytes, and the free-memory pointer
update for arbitrary domain and digest words. It uses the packed model without
the tail clear, so the checker requires a module that never reads `MSIZE`. The
STATICCALL proof keeps the
cleared output word, request, child result, returndata, journal, and remaining
gas. It requires a paid GAS sample that covers the incoming message budget.
The checker compares the remaining MIR, including the success and revert
paths and the immutable read, after contracting the two checked expansions.
Independent replay compares the original operations with the lowered form at
a concrete sampled budget. It catches a shifted payload store, a corrupt
scratch clear, and a request too small to run the recovery precompile.

The authorization ABI entry certificate starts at PC zero and reaches the
deadline check for a complete, canonical head. It checks selector dispatch,
both address guards, and the boolean guard. The emitted arena agrees with
both captured MIR entry configurations, including the authorization object
and the signature calldata span. Independent replay reaches the cut with
the exact gas charged by dispatch and decoding, exhausts gas one unit below
it, and rejects noncanonical address and boolean words. The next proof
links the emitted timestamp check to both typed MIR branches, including the
expiry branch, and checks the charge on either edge. The expired path
continues through the emitted error encoder to REVERT. The kernel proves the
exact `Error("signature expired")` payload, remaining gas, and rollback for
a funded invocation, and the out-of-gas result for every smaller balance.
For an unexpired authorization with a nonwrapping nonce increment, the
prefix continues through the emitted mapping hash, warm or cold SLOAD, and
checked-add guard
to the nonce SSTORE. The proof derives the canonical key, old nonce,
incremented nonce, residual gas, and warmed journal from ABI entry. It
composes with the typed store continuation, including the write's gas sentry.
Independent replay checks the store boundary with cold and warm slots and
different old values.

The nonce-to-exit theorem starts at that exact frame, executes the typed
SSTORE, and resumes either recursive evaluator. Both continuations produce
the same outcome, returned bytes, gas, work and journal as the emitted
runtime. Where the nonce matches and the write and encoding are funded, the
kernel derives the six-word signing record, its Keccak hash and the active
memory required by the packing proof. This slice costs 217 gas after the
write. Independent replay checks the record and charge, then checks whole
receipts for a valid signature, a mismatched nonce, a bad signature, and the
SSTORE gas sentry.

The separate emitted recovery certificate reads the actual GAS and STATICCALL
bytes from the captured runtime. GAS either exhausts the frame or deducts
two gas and pushes its remaining balance directly into STATICCALL. Given the
matched scratch memory, calldata slice, stack arguments and journal at that
cut, the kernel derives the MIR message budget from the frame. It compares
both memory debits, the EIP-150 split, the child result, unused gas and work.
The recursive evaluator substitutes both captured MIR expansions in the same
callback. The emitted packing proof starts with the domain word read from
the captured runtime, a symbolic digest, and a live memory arena that already
covers the entire allocation. It checks the 32 emitted instructions through
the next hash boundary, including the free-memory pointer, the five stores,
the exact stack and memory, and the 96-gas charge. The recovery proof checks
the child message with the remaining physical budget. The evaluator also
uses the typed MIR store at both emitted SSTORE sites, preserving the gas
sentry, slot warming, and refunds from transaction-original and current
values. The certified regions resume the same frame at smaller work budgets,
so the nonce write, packing, recovery, and authorization write compose in
one invocation.
Independent replay runs a signed authorization reentered by the token during
transferFrom. It checks committed writes and logs, the clear refund and outer
rollback. The changed-domain counterexample agrees with Rust running the
altered domain immediate in the runtime. Changing the recovery GAS or the
authorization word also changes the committed result. Other authorization
instructions still execute as bytecode, including dispatch, the checks and
hashes around these regions, and low-gas exits inside the packing sequence.

The reentry certificate executes Morpho's emitted dispatcher and substitutes
the actual captured `owner()` MIR at the checked getter PC. Both typed bodies
read arbitrary slot-zero data and publish the same address as the emitted
instructions, including the discarded high bits, slot warming, memory charge,
remaining gas and work. The recursive driver proves that this substitution
preserves the entire EVM result across nested calls and continuations.
Independent replay covers a token that reenters the getter, retains its
result on success and loses its write on the outer revert. Other selectors
without certified regions execute with the bytecode interpreter. Whole-body
typed correspondence for reentrant writes remains open.

The ABI gas certificate starts at PC zero for Supply, Repay,
SupplyCollateral, Liquidate and FlashLoan. It accepts arbitrary modeled
calldata, transaction state, block context and gas for the five selectors.
It derives the residual gas at the helper, or the terminal result if
execution halts first. The kernel proves that the signed debits balance and
that resuming the reached frame is equivalent to uninterrupted execution.
The prepared Cancun message proofs also bind both memory debits, the account
charge and the EIP-150 split to the emitted CALLs and Liquidate STATICCALL.
For a forwarded call, the ledger records the unused gas returned by its
actual child. Independent replay checks the ABI-to-helper frame in each
supplied world and on all five nonempty callback routes. It also checks
nested reentry, callback reverts and exceptions, and out-of-gas before the
helper. The FlashLoan test samples gas in the callback itself.

The CALL debit lemma relates the EVM input and output memory steps to
MIR's cumulative debit. It covers both unpaid legs, including an input
that fits the budget and an output that does not. The existing
`safeTransferFrom` proof instantiates it using the active memory derived
from the emitted setup. Other incoming budgets and the continuation
obligations at reachable replacements remain to be discharged.

The concrete ABI-to-exit certificates compose both segments for the
supplied input, resume with the exact residual gas, and then
prove reachability in the emitted runtime and both captured MIR bodies.
Valid alternate bytes offsets use the concrete trace from the dispatcher
exit. The certificates check the stack, ABI words and FMP at the helper cut.
Each execution resumes with its own reached memory and journal, so the proof
carries the actual writes
from the prefix into the suffix. On success it compares the ABI publication,
committed accounts and logs. On revert it compares the payload and rollback
to the owning checkpoint. The bytecode prefix supplies gas at the cut and
the prefix's message budgets. The MIR suffix derives its GAS sample and
CALL budget from the checked Cancun schedule. The kernel compares those
values with the emitted suffix trace. MIR uses its own token, warmth, code
presence and FMP together with the physical entry gas and active memory.
The empty token-code path also prices the emitted error handler and its
scratch memory expansion. The kernel checks predicted early exhaustion
against the emitted trace and its sample and call ledgers. On a paid CALL, the MIR executable child
result supplies returned gas, return data and the active parent memory.
The six checked helper continuation prices and the caller's published
return cost jointly determine whether the parent exhausts its budget and
how much gas remains on an affordable exit. The kernel checks that result
against the emitted trace through the exact ABI exit. The complete ABI proof
compares exact exit gas, published bytes, committed effects and rollback.
The independent replay checks the physical refund.

`MorphoAbiSuite.lean` assembles separate certificates for the five callers.
Each certificate composes short transitions over complete states. The
instruction-aligned image chunks and concrete Keccak digests have
correspondence theorems to the list decoder and original hash. Rust replay
independently checks the physical frames at the ABI decoder exit and helper
PC, and the complete ABI exit, including exact gas and refund.
`--caller-worlds` changes the concrete inputs used to derive the certificates.
An all-input prefix simulation, general private-memory correspondence and physical MIR
instruction pricing remain open. The low-gas Supply fixture reaches the
helper with 1,343 gas and exhausts it at the cold code-size check. The
independent Rust replay and the kernel agree on out-of-gas and rollback. At
36,420 root gas Supply reaches CALL with zero gas after taking the sample.
With 36,520 gas it pays for CALL, resumes from child failure with zero
remaining gas, and exhausts the budget in the continuation. Replays also
cover a paid CALL that returns child failure with enough gas for an
ordinary parent revert, and a successful child one gas below and at the
ABI publication fee.

The independent replay preserves the emitted prefix bytes and PUSH widths.
A trampoline supplies the helper's entry stack and relocates the no-code
target within the test image. The child returns its GAS word and calldata.
Lean and the Rust executor agree on 95,572 versus 95,569 gas for a cold token
and 98,033 versus 98,029 for a warm token after a paid mutation. The payload
is identical in each pair. A separate wrapper reads the entire active memory at
CALL on a dirty entry and detects a shortened FMP bump. Both replays preserve
the emitted prefix on the successful side. Compiling with and without the
capture reproduces the same ABI and creation and runtime bytecode. The
continuation replay executes relocated emitted instructions and checks all six
paths with Lean and the Rust executor. A child that writes storage and then
reverts leaves the checkpoint unchanged. A successful child that returns false
also loses its write when the enclosing helper reverts. The independent ABI
replays execute the unchanged runtime from each of the five public selectors.
They check committed storage and logs on success and full rollback on both a
token revert and a false result.

| Gap | Current boundary | Evidence needed to close it |
| --- | --- | --- |
| General loop proof support | Cutpoint invariants over typed MIR preserve ordered effects, exits and divergence. Real certificates cover calldata, memory and storage loops, including a runtime-bounded fill. | Apply the framework to more changed CFGs. Automatic recognition currently covers supported shapes. |
| Arbitrary state and aliases | Automatic universal caller-state proofs within the defined 64 KiB domain; explicit fixtures for broader operation families | Universal account/memory relation with aliasing, reentry, rollback and fresh allocation obligations. |
| Whole-function MIR interfaces | Automatic typed products/slices, void/multiple results, acyclic calls and recursive direct-call graphs with checked logical bodies | ABI entry, physical frame and allocation correspondence, recursion that needs different logical actions and broader defined memory domains. |
| EVM entry stacks and indirect transfers | Fixed or symbolic entry stacks, checked physical-entry bounds, stack-carried jump and conditional targets, and compiler-bound table proofs with entry coverage for resolved jumps | Entry coverage through unresolved computed jumps, independent certification of block placement, and broader physical stack, gas and state correspondence. |
| Importer correctness | Checked typed source tables for the ABI, call, placement and loop certificates, checked exact scheduled EVM graphs, and checked emitted relocation operands | Additional canonical source forms and opcode semantics outside the admitted proofs. Capture provenance, the independent text decoders and fork price tables remain within the trust boundary. |
| Physical code and resource correspondence | Generated ABI-to-bytecode certificates for supplied inputs, with all-budget gas results and exact physical cuts. | Symbolic MIR-to-physical placement, general caller work pricing and gas-sensitive transfers. |
| Fork and transaction completeness | Signed set-code authorization and fee settlement through Osaka. Amsterdam split-gas pairs in the explicit-world CLI and compiler hooks, EIP-8024 stack operations, nested calls and creation, and all five signed EIP-2718 envelope types. Header-bound blocks also check system calls, execution requests and the exact block access list. | Larger states, blocks and execution bounds and cases outside the admitted fork and transaction inventory. |
| Practical evaluation and review | Full pinned census, scoped rechecks, a serial stateful corpus, and a locally reproduced backend handoff. | Wider corpus coverage, faster default proofs, and external soundness review. |

In the initial sample, the largest blockers were unknown EVM entry heights and
MIR functions outside the single integer-result fragment. Automatic typed source
execution now covers those interfaces; ABI/layout and memory-domain obligations
continue to limit the selected real-contract checks. Removed function
identities, shared declaration/phase changes, internal calls, dynamic return
jumps and local calldata reads also remained unsupported. Lowering a status to
`verified` without addressing its obligation would hide a gap, not close it.

## M5 pinned corpus reproduction

The serial census used the frozen capture compiler and Rust replay binary
with the checker at `f82a7f6f9e3addab98031dfb45f014df5d4a42e3`. It selected
all 2,228 captures at seed zero with a three-second per-invocation budget.
Every capture ID matches the earlier frozen audit. The ID binds the region
descriptor and both raw snapshots. Plain and capture compilations emitted
identical ABI, creation bytecode, and runtime bytecode for all three cases.
The timing column sums elapsed capture checks. Shared proofs are charged to
the check that first ran them.

```sh
pin=target/tv-pinned-corpus.wa91PI
LEAN_NUM_THREADS=1 uv run --locked --all-packages python solar-tv/evaluate \
  --solar "$pin/solar" --all --timeout 3 --seed 0 \
  --output target/tv-m5-pinned
```

The census reports default certificate modes. Verified means the kernel
checked the claim under the assumptions in that check's report. The
optional initialized-heap and funded-call policies are reported separately.
Rust independently parses the supported IR and supplies replay evidence
for recorded counterexamples and the explicit regressions. Per-pass
certificates retain their logical effect, gas, ABI, and placement boundaries.

### Fingerprints

The capture compiler reports
`0.8.36+commit.f1707e10.solar.0.3.0-dev`. The audit used
`leanprover/lean4:v4.34.1` and the Rust EVM pin
`9b037449c846515624ff6afde739f2b764851446`.

| Artifact | SHA-256 |
| --- | --- |
| Capture compiler | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Rust replay executable | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| Census checker | `e4c2704723cc9b8505e9171d3a6f507b98eccbc9a255139a5fc5e9f9c7352c4f` |
| Input manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |

| Contract | Archive SHA-256 | Standard JSON SHA-256 | ABI and bytecode outputs SHA-256 |
| --- | --- | --- | --- |
| Solady WETH | `c11acaeeacb1e3b2fbf8d30751a8a1ed946ba5dd2bc83c59fdc987418e70da1a` | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `32e09e2f7476ae918a7a576c7f3c70e50dca5ba630e656846d00ace3666a8093` | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `5e5fb3a0613c6ec21d8b61be398fc1ee325fcce75b144d13107356276d288213` |
| Morpho Blue | `00c2209827e5d5c705847cccdbb10e36101b2d800f2cb30fe3ee5773dcc26a00` | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `8ef2219d25d2b256dad76949a880ba655074bee6eb7f53bdf38e14381f43d8a0` |

The sorted capture IDs, joined with newlines and a final newline, hash to
`50e6a2e387eec2fe5fefdef2f8dca85cac568bf1bdd051d9650dbf44b1a3e95a`.
The full `target/tv-m5-pinned/results.json` hashes to
`02d3f4dda97d0901441a5efd853e337df9fafdba8b327b351c1e46d34a3334e6`.

### Full census by contract and pass

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 283 | 20 | 27 | 0 |
| OpenZeppelin ERC20Mock | 372 | 314 | 25 | 33 | 0 |
| Morpho Blue | 1,526 | 942 | 344 | 240 | 0 |
| **Total** | **2,228** | **1,539** | **389** | **300** | **0** |

Failed combines counterexamples, inconclusive outcomes and tool errors.
The first run spent 5,099.3 seconds inside capture checks. A host sleep
interrupted the wall clock during Morpho. The longest passes by recorded
check time were MIR `cfg-simplify` at 671.0 seconds, EVM IR `block-layout`
at 513.1 seconds, and MIR `egraph` at 427.3 seconds.

| Layer | Pass | Captured | Verified | Unsupported | Timed out | Failed | Seconds |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| evmir | `block-cse` | 10 | 5 | 3 | 2 | 0 | 18.5 |
| evmir | `block-layout` | 368 | 290 | 68 | 10 | 0 | 513.1 |
| evmir | `cfg-simplify` | 7 | 5 | 2 | 0 | 0 | 8.6 |
| evmir | `cfg-simplify-early` | 291 | 124 | 151 | 16 | 0 | 349.6 |
| evmir | `compact-pushes` | 118 | 69 | 44 | 5 | 0 | 254.0 |
| evmir | `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 | 2.8 |
| evmir | `dce` | 2 | 0 | 0 | 2 | 0 | 8.8 |
| evmir | `inline-returns` | 14 | 7 | 6 | 1 | 0 | 26.2 |
| evmir | `late-word` | 19 | 16 | 2 | 1 | 0 | 30.6 |
| evmir | `loop-layout` | 29 | 27 | 2 | 0 | 0 | 46.3 |
| evmir | `outline` | 7 | 1 | 0 | 6 | 0 | 23.3 |
| evmir | `peephole-early` | 35 | 33 | 2 | 0 | 0 | 52.3 |
| evmir | `reorder-expressions` | 1 | 1 | 0 | 0 | 0 | 2.3 |
| evmir | `reorder-pushes` | 5 | 1 | 4 | 0 | 0 | 4.8 |
| evmir | `stack-normalize` | 5 | 3 | 2 | 0 | 0 | 8.5 |
| evmir | `stack-reschedule` | 17 | 6 | 11 | 0 | 0 | 36.1 |
| evmir | `tail-merge` | 49 | 45 | 3 | 1 | 0 | 70.0 |
| evmir | `terminal-dedup` | 124 | 103 | 17 | 4 | 0 | 211.6 |
| mir | `byte-run-loads` | 14 | 13 | 0 | 1 | 0 | 39.9 |
| mir | `call-cleanup` | 1 | 1 | 0 | 0 | 0 | 5.8 |
| mir | `cfg-simplify` | 144 | 116 | 2 | 26 | 0 | 671.0 |
| mir | `check-elim` | 7 | 7 | 0 | 0 | 0 | 15.6 |
| mir | `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 | 1.2 |
| mir | `cse` | 48 | 34 | 3 | 11 | 0 | 168.5 |
| mir | `dce` | 86 | 62 | 0 | 24 | 0 | 326.7 |
| mir | `dead-arg-elim` | 11 | 0 | 0 | 11 | 0 | 39.6 |
| mir | `egraph` | 116 | 82 | 8 | 26 | 0 | 427.3 |
| mir | `evm-inst-schedule` | 32 | 31 | 0 | 1 | 0 | 69.2 |
| mir | `function-dce` | 3 | 0 | 0 | 3 | 0 | 10.0 |
| mir | `indvar-simplify` | 2 | 2 | 0 | 0 | 0 | 3.5 |
| mir | `inline` | 58 | 29 | 11 | 18 | 0 | 35.0 |
| mir | `integer-cleanup` | 35 | 27 | 0 | 8 | 0 | 80.6 |
| mir | `jump-threading` | 52 | 40 | 0 | 12 | 0 | 240.6 |
| mir | `licm` | 1 | 1 | 0 | 0 | 0 | 3.3 |
| mir | `lower-abi` | 65 | 53 | 2 | 10 | 0 | 244.5 |
| mir | `lower-abi-encode` | 16 | 13 | 0 | 3 | 0 | 49.5 |
| mir | `lower-alloc` | 19 | 10 | 8 | 1 | 0 | 79.2 |
| mir | `lower-arithmetic` | 16 | 8 | 8 | 0 | 0 | 47.4 |
| mir | `lower-builtins` | 6 | 5 | 1 | 0 | 0 | 12.3 |
| mir | `lower-checks` | 31 | 28 | 1 | 2 | 0 | 56.2 |
| mir | `lower-dispatch` | 73 | 0 | 0 | 73 | 0 | 10.6 |
| mir | `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 | 6.6 |
| mir | `lower-immutables` | 1 | 1 | 0 | 0 | 0 | 2.0 |
| mir | `lower-integers` | 55 | 49 | 6 | 0 | 0 | 122.8 |
| mir | `lower-mapping-slots` | 32 | 22 | 10 | 0 | 0 | 83.5 |
| mir | `lower-memory-objects` | 27 | 21 | 5 | 1 | 0 | 80.7 |
| mir | `lower-memory-zero` | 1 | 1 | 0 | 0 | 0 | 2.6 |
| mir | `lower-slices` | 1 | 1 | 0 | 0 | 0 | 2.4 |
| mir | `lower-structs` | 1 | 0 | 0 | 1 | 0 | 3.7 |
| mir | `memory-dse` | 10 | 3 | 5 | 2 | 0 | 28.2 |
| mir | `memory-dse-unread` | 1 | 1 | 0 | 0 | 0 | 2.4 |
| mir | `merge-aborts` | 42 | 42 | 0 | 0 | 0 | 69.0 |
| mir | `place-reads` | 33 | 27 | 1 | 5 | 0 | 158.2 |
| mir | `sccp` | 12 | 12 | 0 | 0 | 0 | 39.9 |
| mir | `simplify-phis` | 1 | 0 | 1 | 0 | 0 | 2.2 |
| mir | `specialize` | 1 | 1 | 0 | 0 | 0 | 8.1 |
| mir | `spell-width-tests` | 38 | 28 | 0 | 10 | 0 | 89.2 |
| mir | `storage-dse` | 10 | 10 | 0 | 0 | 0 | 30.0 |
| mir | `storage-promotion` | 12 | 12 | 0 | 0 | 0 | 40.3 |
| mir | `word-sequence` | 6 | 4 | 0 | 2 | 0 | 20.8 |
| mir | `word-sequence-early` | 1 | 1 | 0 | 0 | 0 | 2.0 |

### Exact capture retries

The evaluator takes a JSON list of capture IDs for targeted retries. It
recompiles the input both ways and rejects requested IDs it cannot find.
At 40 seconds per prover invocation, both WETH `compact-pushes` windows
and Morpho `block-layout` `bb452` verified through shared module-entry
proofs. These checks recover three unsupported census rows. A targeted
eight-second run verified WETH `bb89` through the ordinary evaluator's
new regional fallback. The kernel checked its caller height bound from
both physical entries before checking the local recipe. WETH `bb78`
uses the whole-entry shared-interaction proof at 40 seconds. The regional
retry at eight seconds declined its `STATICCALL` context.

The three-second repeat of the two open checks next to the host sleep
verified the Morpho `setFeeRecipient` CFG rewrite. The `repay`
`lower-integers` region remained unsupported. These runs preserve the
original census and its proof budgets.

The largest group of open default checks at this budget is EVM IR
`cfg-simplify-early`, with 151 unsupported and 16 timed out. MIR
`lower-dispatch` reuses the results of its grouped proofs across all
73 capture rows, so per-invocation time and per-capture counts have
different denominators. The saved full coverage join retains proofs
from longer or scoped runs.

### Scoped certificates

All 11 previously scoped captures reproduced at 60 seconds per prover
invocation. The selected retries matched the census IDs, input fingerprints
and compiler outputs. The other four fresh additions use default proof
modes. Whole-entry proofs cover three of those rows, and the CFG retry
covers `setFeeRecipient`. The fresh evidence covers 1,554 distinct captures.
The historical join covers 2,228 under its recorded scopes and budgets.

| Layer and pass | Scoped verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| MIR `cse` | 3 | 0 | 0 | 0 |
| MIR `memory-dse` | 5 | 0 | 0 | 0 |
| EVM IR `late-word` | 2 | 0 | 0 | 0 |
| EVM IR `peephole-early` | 1 | 0 | 0 | 0 |

`--valid-heap` retains the initialized cursor, aligned active memory, and
caller assumptions of the CSE and DSE certificates. The `_accrueInterest`
certificate hit Lean's 2 GiB worker limit even though the two Rust exporter
builds generated identical Lean source. Splitting the procedures still hit
that limit during kernel checking. The checker now gives the certificates
that use cursor reasoning a 4 GiB worker budget. All eight heap-policy
checks then verified using the original pinned replay binary. The scoped
regressions still exercise wrong cursor writes and observable erased stores
in Lean and Rust.

`--funded-calls` keeps the three call windows under their explicit
stable-child budget and reply policy. The corresponding default checks
remain unsupported in this retry. The kernel checks the request and the
parent's gas, memory, returndata and journal at resume under the stated
child policy. A gas-observing child may distinguish the windows outside
that domain. [Funded call scope](#complete-pinned-evm-ir-capture-coverage)

| Artifact | SHA-256 |
| --- | --- |
| Checker for exact entry, funded and expanded runs | `3503d562091b1ab4e6fe8eb94b58924677bc72e58263fc97520582071ef15854` |
| Checker for 4 GiB heap runs | `fce88612c8ff56e5000ae4d10dc75e5382a599ef07ac9c5440f6c10b00505a7f` |
| `target/tv-m5-auto/results.json` | `8def0829f70528ff9b8492ee2b40a32034c9e37e612d9d9f77f17b15922f781c` |
| `target/tv-m5-caller-fallback/results.json` | `e80872322891373a6d10c3b5576bc587adddea3a53fc73b087abf5c1ceaa65e8` |
| `target/tv-m5-heap-4g/results.json` | `8c9f20b838ac6c588cd34d2f6e92b415da00ef47fb6a940b4bfcdb441ab64699` |
| `target/tv-m5-funded/results.json` | `1303d831c0ffa8a5c24c44ea1934872cd76db0176b65676e3e6cbdd95e831286` |
| `target/tv-m5-sleep-repeat/results.json` | `e497a25f7067b3fda8589e7fc0b2c977dd7795e5c9865355d71ea885f896e5d3` |

### Expanded stateful corpus

The separate `evaluation-stateful.json` manifest pins `StatefulRoutes`.
Its loop copies a dynamic ABI array, writes through a memory alias, updates
storage and invokes an observer that reenters and writes the same slot.
The full three-second run verified 45 of 73 captures, with 28 unsupported
and zero timeouts or failures. Capture preserved ABI and both bytecode
outputs. Rust replay with the emitted observer verifies that the call
returns `[2,4]` and commits a total of 19. A second run with a reverting
observer restores the initial total of 7 after both the loop and reentrant
write. These are concrete runtime observations.

| Artifact | SHA-256 |
| --- | --- |
| Stateful manifest | `3193db94999b3c2378199626e15bda339217fd8c138c819b63cf451f2cb76c2f` |
| Stateful source | `c238959957f733376ea73430c7974aae53da4ca7abea20885bb6f7dd91ebe94d` |
| Stateful Standard JSON | `f5345069cad40e42e410d0b1557b1acd3acf51e0e1102e22ab8b475cbe25615e` |
| Stateful ABI and bytecode outputs | `5322eaf19402b77fbc90275c989c2a1e3786cf7995209af38dd54fb9c32f778f` |
| `target/tv-m5-stateful/results.json` | `0e92bf449176ed5131959fa4601ec1352059405bbd88531a8fd0ec4e214c035c` |

Scheduled and manually dispatched CI run both manifests serially and
retain the full capture pairs, timing, fingerprints and check logs.
The `StatefulRoutes` replay is part of the validator regression suite.
The workflow was parsed locally and the pinned evaluator invocations
were exercised in the worktree. A hosted CI run remains pending.
Six focused validator regressions, four subtests and three compiler-hook
tests passed serially. The repository Python check also passed, including
its 104 EVM rule tests on one worker.

The backend handoff for Troy records the ABI compiler artifacts, the
independent replay evidence, and the joint Lean 4.35.0 proofs. The proofs
connect pinned `solidity-lean` lowered MIR and EthLib execution through
the local backend theorem for 11 symbolic Cancun paths in `Entry` and
`Routes`. [Backend handoff](BACKEND_HANDOFF.md)

## Rebased pinned corpus verification

The replay port at `4c1597a6be31fe592793957f6636c87395a42489` was
checked on `origin/main` at `ded14175dc356dade2a9d232c1532377242fd799`.
The compiler and replay binaries were built together with Rust 1.100.0
and the workspace `evm2` revision
`7c9f3b6deb23005fc84596ba1b13a6492d942014`. Builds, proof checks, and
replays ran serially using the existing target directory.

A clean Lean 4.34.1 build completed all 267 jobs. The regenerated backend
certificates checked 11 symbolic Cancun paths and six lowered MIR
pass compositions against the rebased compiler, and both consumer
instantiations checked. Lean 4.35.0 checked both
`BackendAdapter.full_composition` theorems with the pinned solidity-lean
and EthLib models. Both fixtures retained the recorded first-lowered
MIR and creation and runtime bytecode fingerprints. Independent Rust
replay matched 47 concrete runtime observations. The changed `Routes`
runtime failed the Lean result proof and reverted on the sampled call
in Rust. The [backend handoff](BACKEND_HANDOFF.md) states the quantifiers
and runtime frame boundary.

### Fingerprints

| Artifact | SHA-256 |
| --- | --- |
| Compiler `0.8.36+commit.00b0c5b6.solar.0.3.1-dev` | `63db1d912b34cdd984d8acbe22e67bae7021db00ee7a5ff98ae1ee4b16d0a7b7` |
| Rust replay | `fa6d3b5a2a90a44c75e6889ca01e752fed083ba6144bb6188457f351c763bb07` |
| Census checker | `fce88612c8ff56e5000ae4d10dc75e5382a599ef07ac9c5440f6c10b00505a7f` |
| Retry checker | `e09038907415ffb2bf80b4fc94072a6c07f164dc3881e065ed938f904bb5b25b` |
| Contract manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| Stateful manifest | `3193db94999b3c2378199626e15bda339217fd8c138c819b63cf451f2cb76c2f` |
| Sorted contract capture IDs | `1dbe226425c61e15c1e67c82418b7e24704e9cabbfc5a5bddf7d401cec3b67e0` |
| `target/tv-rebase-corpus/results.json` | `10347070b0619ac65548e40b47d895486cac7aab6a623e3ea117c254bba5bb09` |
| `target/tv-rebase-retries/results.json` | `560ad8358173e4feea00cf3e175c73ff103fa6dbd433d61f63c359e81700911a` |
| `target/tv-rebase-stateful/results.json` | `a554353c8e0205dffd39ce36118a69956a32e024d3d06a68988cfc760bc62ab5` |
| `target/tv-rebase-stateful-retry/results.json` | `5c2ca0c5fdaee8251d8fcf6d509b9f7551379eda3d77ecb6f4ee4542da5543c3` |

The archived Solidity sources and Standard JSON fingerprints match the
M5 inputs for all three contracts. Each manifest case emitted identical
ABI, creation bytecode, and runtime bytecode with capture enabled and
disabled. WETH and Morpho also retained the M5 output hashes. ERC20Mock
retained its ABI, and the [heap-floor update](https://github.com/paradigmxyz/solar/commit/1d7a16ded48bb05475b306f98e35f738bb37869b) shortened the runtime from
1,035 to 1,029 bytes. Its new output SHA-256 is
`cc08afe22ffb773671fc282b4b60a515b7ffc822b6fd8fff80779954ba235984`.
The rebased corpus shares 500 exact capture IDs with M5 and has 1,728
new IDs. The 73 StatefulRoutes IDs and its output hash match M5.

### Default census and exact retries

The default census selected every capture at seed zero with three
seconds per prover invocation. The initial contract totals were 1,547
verified, 369 unsupported, 311 timed out, and one tool error. macOS
returned `EPERM` when cleaning up a group whose processes had already
exited. Commit `4481d18db` preserves timeout status after confirming
the group leader has exited. The regression checks also exercise
termination of a live child.

The 15-second retry recovered all seven previously verified captures
that lost verification on identical IDs. The retry checked 18 captures
in all because the ERC20Mock ABI root proof needs its function-local
premises. The stateful run initially verified 44 captures. Its only
timeout verified at 15 seconds. Neither run produced a counterexample.
All verified results retain the model and caller assumptions in their
individual reports. Default MIR proofs can leave physical gas and
placement outside their observations.

| Contract | Captured | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 284 | 20 | 26 | 0 |
| OpenZeppelin ERC20Mock | 373 | 308 | 26 | 39 | 0 |
| Morpho Blue | 1,525 | 962 | 321 | 242 | 0 |
| **Contract total** | **2,228** | **1,554** | **367** | **307** | **0** |
| StatefulRoutes | 73 | 45 | 28 | 0 | 0 |

The per-pass table includes the recovered exact retries.

| Layer | Pass | Captured | Verified | Unsupported | Timed out | Failed |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| EVM IR | `block-cse` | 10 | 7 | 1 | 2 | 0 |
| EVM IR | `block-layout` | 368 | 286 | 68 | 14 | 0 |
| EVM IR | `cfg-simplify` | 7 | 5 | 2 | 0 | 0 |
| EVM IR | `cfg-simplify-early` | 291 | 125 | 151 | 15 | 0 |
| EVM IR | `compact-pushes` | 118 | 68 | 44 | 6 | 0 |
| EVM IR | `copy-loop-blocks` | 2 | 2 | 0 | 0 | 0 |
| EVM IR | `dce` | 2 | 0 | 0 | 2 | 0 |
| EVM IR | `inline-returns` | 14 | 5 | 6 | 3 | 0 |
| EVM IR | `late-word` | 19 | 16 | 2 | 1 | 0 |
| EVM IR | `loop-layout` | 29 | 24 | 2 | 3 | 0 |
| EVM IR | `outline` | 7 | 1 | 0 | 6 | 0 |
| EVM IR | `peephole-early` | 35 | 32 | 1 | 2 | 0 |
| EVM IR | `reorder-expressions` | 1 | 1 | 0 | 0 | 0 |
| EVM IR | `reorder-pushes` | 5 | 3 | 0 | 2 | 0 |
| EVM IR | `stack-normalize` | 5 | 2 | 2 | 1 | 0 |
| EVM IR | `stack-reschedule` | 17 | 11 | 0 | 6 | 0 |
| EVM IR | `tail-merge` | 49 | 44 | 3 | 2 | 0 |
| EVM IR | `terminal-dedup` | 124 | 105 | 18 | 1 | 0 |
| MIR | `byte-run-loads` | 14 | 12 | 0 | 2 | 0 |
| MIR | `call-cleanup` | 1 | 1 | 0 | 0 | 0 |
| MIR | `cfg-simplify` | 144 | 117 | 2 | 25 | 0 |
| MIR | `check-elim` | 8 | 6 | 1 | 1 | 0 |
| MIR | `coalesce-allocs` | 1 | 1 | 0 | 0 | 0 |
| MIR | `cse` | 48 | 34 | 3 | 11 | 0 |
| MIR | `dce` | 86 | 62 | 0 | 24 | 0 |
| MIR | `dead-arg-elim` | 11 | 0 | 0 | 11 | 0 |
| MIR | `egraph` | 116 | 88 | 8 | 20 | 0 |
| MIR | `evm-inst-schedule` | 31 | 29 | 1 | 1 | 0 |
| MIR | `function-dce` | 3 | 0 | 0 | 3 | 0 |
| MIR | `indvar-simplify` | 2 | 2 | 0 | 0 | 0 |
| MIR | `inline` | 58 | 29 | 12 | 17 | 0 |
| MIR | `integer-cleanup` | 35 | 26 | 0 | 9 | 0 |
| MIR | `jump-threading` | 52 | 42 | 0 | 10 | 0 |
| MIR | `licm` | 1 | 1 | 0 | 0 | 0 |
| MIR | `lower-abi` | 65 | 55 | 2 | 8 | 0 |
| MIR | `lower-abi-encode` | 16 | 14 | 0 | 2 | 0 |
| MIR | `lower-alloc` | 19 | 10 | 8 | 1 | 0 |
| MIR | `lower-arithmetic` | 16 | 9 | 7 | 0 | 0 |
| MIR | `lower-builtins` | 6 | 5 | 1 | 0 | 0 |
| MIR | `lower-checks` | 31 | 30 | 0 | 1 | 0 |
| MIR | `lower-dispatch` | 73 | 0 | 0 | 73 | 0 |
| MIR | `lower-evm-shaped` | 3 | 2 | 0 | 1 | 0 |
| MIR | `lower-immutables` | 1 | 1 | 0 | 0 | 0 |
| MIR | `lower-integers` | 55 | 50 | 4 | 1 | 0 |
| MIR | `lower-mapping-slots` | 32 | 21 | 10 | 1 | 0 |
| MIR | `lower-memory-objects` | 27 | 25 | 2 | 0 | 0 |
| MIR | `lower-memory-zero` | 1 | 1 | 0 | 0 | 0 |
| MIR | `lower-slices` | 1 | 1 | 0 | 0 | 0 |
| MIR | `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| MIR | `memory-dse` | 10 | 4 | 5 | 1 | 0 |
| MIR | `memory-dse-unread` | 1 | 1 | 0 | 0 | 0 |
| MIR | `merge-aborts` | 42 | 41 | 0 | 1 | 0 |
| MIR | `place-reads` | 33 | 29 | 0 | 4 | 0 |
| MIR | `sccp` | 12 | 12 | 0 | 0 | 0 |
| MIR | `simplify-phis` | 1 | 0 | 1 | 0 | 0 |
| MIR | `specialize` | 1 | 1 | 0 | 0 | 0 |
| MIR | `spell-width-tests` | 38 | 30 | 0 | 8 | 0 |
| MIR | `storage-dse` | 10 | 10 | 0 | 0 | 0 |
| MIR | `storage-promotion` | 12 | 11 | 0 | 1 | 0 |
| MIR | `word-sequence` | 6 | 3 | 0 | 3 | 0 |
| MIR | `word-sequence-early` | 1 | 1 | 0 | 0 | 0 |

### Amsterdam replay after the evm2 bump

The pinned engine reconciles a returned child reservoir against the
parent's outstanding execution-gas spill after merging the child's
successful ledger. Lean now models that order for success, revert,
and halt. The repayment preserves the signed rollback checkpoint, and
the suspended-frame linkage and reservation refund proofs still check.

The action trace covers a grandchild revert followed by a successful
child with a negative ledger. A sibling trace repays two of four
spilled units and retains the other two in the spill counter until
rollback. In the raw Amsterdam bytecode fixture, the successful
delegatecall restores 47,920 units of spilled execution gas, leaving
159,638 execution gas and 50,000 reservoir gas. Rust replay independently
matches these traces and the success, revert, and halt journal outcomes.
The final Lean 4.34.1 build completed all 267 jobs and all 11 targeted
transaction tests passed with the Rust 1.100 replay binary.

### Priced Amsterdam message entries

`check_amsterdam_messages.py` binds the first lowered MIR of a compiler
capture to its Amsterdam runtime. Lean follows the actual caller prefix
to obtain the execution balance, reservoir, signed ledger, spill, and
reached GAS samples. It independently decodes the MIR and evaluates it to
the corresponding message. Matching checks the operands, prepared child
environment and input, both gas pools, and the journal checkpoint. The
agreed child runs with the ordinary recursive Amsterdam interpreter. Lean
settles each continuation, executes the remaining MIR, and checks the final
status, bytes and journal against the emitted runtime. The receipt carries
that equality as a proof.

`split_exact` proves that state reservations spill before EIP-150 clips
execution gas. It quantifies over the meter, reservation, request and
stipend. The settlement lemmas preserve the inherited checkpoint across
nested exits, including a failed code deposit. The entry checker covers
one reached MIR message with an explicit gas operand for the CALL family,
and uses concrete calldata, accounts and starting meters. A caller whose
physical suffix exhausts after the bound message still needs a refinement
proof relating that exhaustion to the unpriced MIR suffix.

The 21 fixtures cover CALL, CALLCODE, DELEGATECALL, STATICCALL, CREATE and
CREATE2. They exercise execution shortfalls, a reservation spilled by
2,600 gas, insufficient balance, returned GAS values, and parent and child
rollback. The nested DELEGATECALL cases clear a slot whose creation
spilled into execution gas, then run a grandchild that reverts. The
direct child has a signed ledger of `-97920`. Its success repays the
caller's 47,920 spill, while
revert and exceptional halt preserve the pre-child slot charge. The
creation cases check the 183,600 account reservation, 1,530 state gas for
a one-byte code deposit, initcode revert data, and reservation release on
a deposit halt. One CREATE2 constructor calls a child that writes and
reverts before the constructor deposits its code.

The pinned Rust replay checks the final gas pools, state ledger, spill,
refund, data, accounts and logs. For the four CALL types it also observes
the child's initial execution budget through the returned GAS value.
Lean rejects a changed CALL value and a changed CREATE2 salt against the
original MIR. Rust confirms both changes alter the resulting accounts.
Capture preserves the ABI and creation and runtime bytecode.

The replay is built with Rust 1.100 and Cargo's locked evm2 revision
`7c9f3b6deb23005fc84596ba1b13a6492d942014`. The older corpus binary
predates the spill repayment change and disagrees on the nested refill.
The report records fingerprints for the binaries, each runtime, MIR
capture and world, and the axiom set for each certificate. The serial
report SHA-256 is
`e39bc855f3a45988a70080ad6d3fb22d68432e628fb5d430339fbaef0bd69dd4`.

### Non-adjacent GAS and value-bearing reentry

`check_payload_reentry.py` compiles `ValueReentry.sol` for Cancun and
independently binds the first lowered MIR. The emitted caller reads GAS
at PC 11 after 38 gas of entry work. It spends a further 40 gas across 15
instructions before CALL at PC 32. The first calldata word and the earlier
GAS sample form the child input. The second calldata word supplies the
full-width transfer value. Lean checks the actual instructions for every
payload and value word, starting gas balance and fixture journal.

When the prefix is funded, the request is the word for starting gas minus
40, while the pre-CALL execution balance is starting gas minus 80.
Preparation charges use that later balance. The call theorem checks
unaffordable preparation and the same EIP-150 split on the physical and
logical sides, including the value stipend. The logical theorem evaluates
the captured entry, matches the reached GAS site, and establishes the
CALL operands, memory and journal. The proofs use a mutable caller with
the fixture's two-word calldata layout and a starting gas balance that
fits a word for the cap comparison.

The callback's captured MIR reads the incoming word after the four-byte
selector and writes storage slot 7 for an arbitrary word and journal.
The recursive driver binds the actual bytecode callback by its runtime,
address and selector, then checks the raw MIR reply before the owning
CALL settles it. The commit and rollback regressions require that the
captured route is used at depth two. The rejected variant writes slot 8
and fails admission against the original MIR. Pinned Rust confirms the
different slot and matches the terminal observations for the original
cases, including gas shortages, cold and warm forwarding, insufficient
balance, the committed callback, and rollback of both changes and value.
The nested fixtures also compare the outer captured MIR through its final
STOP or REVERT with the same Rust observation.

The symbolic statements cover the admitted caller and callback shapes.
The whole nested executions and changed-slot control use concrete
fixtures. More general reentrant call graphs, arbitrary calldata shapes
and an arbitrary sequence of root messages still need proofs. The serial
report records all 10 cases and the compiler, replay, runtime and MIR
fingerprints. Its SHA-256 is
`89536002e0c3bbd48e13f7f95d371352a1e9613144fe9b417f6faca3ffb68403`.

### Composed caller gas traces

`Amsterdam.CallerTrace.scan` follows the emitted runtime from the actual
entry, recording the reached GAS samples, calls, creations, and tracked
state effects. Each row carries the execution and reservoir meters before
and after the effect, with the forwarded pools for a child. `scan_run`
proves that erasing these rows gives the ordinary Amsterdam interpreter
result for every initial state, meter and fuel. `scan_execute` extends
that equality through root rollback and settlement. The GAS lemma proves
the charged sample or out-of-gas outcome for every starting meter. The
cap lemma proves that any request at or above the post-reservation EIP-150
cap gives the same split as requesting all the remaining execution gas.

`MIR.AmsterdamCaller.checkRoot` follows the typed MIR entry and checks that it
consumes every recorded physical charge in order. It recomputes message
preparation from MIR operands, memory and journal. It shares the ordinary
child execution after comparing the child inputs, initial journal, and split
budget, then checks settlement and the resumed return data and meter. If the
bytecode runs out of gas on an instruction with no MIR charge, the checker
accounts for the events already reached before rolling back the root. The
ordinary Cancun checker also handles this cut. `root_sound` connects an
accepted receipt to the exact emitted runtime's ordinary outcome.

The checker follows reached branches and backedges within the interpreter's
fuel and memory limits. The existing compiler import and fork model supply
the typed capture and opcode prices. The generic theorems apply to any
starting meter and route the checker accepts. Proving that a new capture
is accepted for every symbolic caller input and budget still requires a
correspondence proof. Child executions in this checker use the ordinary
bytecode model. Separate proofs, such as the callback above, connect child
paths to their own captured MIR.

`check_caller_budgets.py` captures the first lowered MIR and checks that
capture leaves the ABI and both bytecode images identical. Its mixed
Amsterdam runtime branches between CREATE and CREATE2 after a value-bearing
CALL, then revisits the same GAS and STATICCALL sites in a loop. The eight
cases compare the complete settled observations against pinned Rust
replay. Lean checks four mixed receipts in the kernel, covering exhaustion
in backend work, call preparation and creation reservation, plus the route
with insufficient balance. The four funded creation routes, including
state-gas spill and root revert, compare executable Lean with Rust. Full
kernel reduction of the funded mixed receipt exceeded the proof budget.
The changed-store control is rejected by the executable checker, and
Rust observes the change from slot 7 to slot 8 and a different result.
The Cancun control checks rollback when a 17-gas budget pays for GAS and
then exhausts on a backend instruction. The kernel also checks the two
cached creation addresses against the regular hash functions. The proofs
report only `propext` and `Quot.sound`. Separate Amsterdam receipts check
funded CREATE with refill and code deposit, funded CREATE2 with nested
rollback, and refund propagation through a delegated child. All three
agree with pinned Rust in `target/tv-caller-budget-nested/report.json`.

The serial report in `target/tv-caller-budgets/report.json` records the
compiler, replay, MIR and runtime fingerprints. It uses Lean 4.34.1 and
Rust 1.100 with evm2 `7c9f3b6deb23005fc84596ba1b13a6492d942014`. Its
SHA-256 is `3092fc45f2f0023b1fecd2114d7381bdc842ca87a2b1cb16b9f942eb11b47231`.

### Amsterdam reentry bound to captured MIR

When given child captures, `CallerTrace.scan` traces nested bytecode frames
using the entered journal, environment, execution meter, reservoir, and
remaining work. `scan_children_sound` proves that each nested record returns
the ordinary raw child outcome at that entry. The trace erases to ordinary
Amsterdam execution, including each parent’s settlement.

`AmsterdamCaller.checkRoot` selects child MIR by the entered owner, code
address and calldata prefix, then checks the actual runtime against the
capture. It checks the raw child journal, stop, and data before settlement.
Unmatched children still execute in the Amsterdam model, including their
nested calls. A mismatched runtime, ambiguous entry, or disagreeing child
MIR fails the check.

Lean checked the emitted `ValueReentry` runtime against the first lowered
MIR with a callback at depth two. Pinned Rust replay agrees on callback
commit, parent rollback, and root exhaustion. In the rollback case the
child’s raw journal contains the write, and the settled root journal does
not retain it. Recompiling with slot 8 in place of slot 7 changes Rust’s
final storage. Both the original captured MIR and the stale image fail
their respective Lean checks. The certificates use `propext` and
`Quot.sound`.

The report at `target/tv-m2-reentry.dRt5Z8/run/report.json` records the
compiler, replay, MIR and runtime fingerprints. Its SHA-256 is
`654e0750458d90944d14a0e42744b5ebb224269ecb4fa41ccfcde1d7b7e7e1e4`.
For this callback capture, the nested receipt is checked per execution.
The [mixed-caller ABI theorem](#abi-entry-through-amsterdam-caller-settlement)
accepts checked child receipts at its matching root entry and outcome.

### Derived symbolic caller prefix

The Cancun symbolic output-offset regression derives the reached prefix,
GAS and CALL PCs, and prefix debit from the emitted runtime. A concrete
execution proposes the path. The kernel checks each proposed transition
for every 256-bit output offset, journal and starting balance in the
admitted 32-byte calldata shape. The path supports the adjacent zero-value
CALL and its output expansion. The guarded callback route and the
full direct MIR comparison are exercised by concrete replay.

The `-Onone` and `-Ogas` builds have different runtime bytes and the same
reached prefix, from PC zero through GAS at PC 24 and CALL at PC 25.
Each passed 13 pinned Rust replays. The compiler, runtime, MIR and replay
fingerprints are in `target/tv-m2-symbolic-route.ZFumsp/{none,gas}/report.json`.

The same discovery now stops before the first reached message. Lean
proves that resuming this cut gives ordinary execution and that the
signed debits account for the remaining gas. The value-bearing caller
uses the discovered PCs and costs on both sides of GAS. The typed MIR
export proposes the GAS instruction index, which Lean checks against
the reached instruction for symbolic calldata words and gas.

An additional 64-byte calldata guard shifts the value caller's GAS from
PC 11 to PC 19 and CALL from PC 32 to PC 40. The tool discovered the new
62-gas entry charge and 40-gas charge between the sample and call.
Lean checked the new symbolic prefix and the lowered MIR binding. Pinned
Rust replay matches all ten funded, exhausted, revert, and reentry cases.
The source, bytecode, and replay fingerprints are in
`target/tv-m2-proposed-callers.MwJfAp/guarded-value/report.json` with SHA-256
`3e206bb901b23854dbb637df53aab488738a4817ae0f49320aa613675c80de68`.
The generated Cancun proof assumes the specified calldata shape and call
operands. The [Amsterdam mixed-caller proof](#abi-entry-through-amsterdam-caller-settlement)
checks its own symbolic selector, repeated calls, and creation paths
from ABI entry.

### Symbolic Amsterdam creation boundaries

The mixed caller reaches CREATE at PC 63 and CREATE2 at PC 113. The
checker binds each reached opcode to its operand list in the first lowered
MIR. Lean proves that, when the environment, ordered operands, journal,
memory and returndata match, physical and MIR preparation agree for
every execution balance, reservoir and signed ledger. Preparation
retains the resumed result or the exact entered child. The proof permits
distinct private continuation PCs, code, and stack tails.

`MessageAgreement` composes preparation with ordinary child execution.
The two preparations run the same child under the same split budget.
Lean also checks that the raw child reply produces the same resumed
result, journal, memory, returndata and meter after deposit, refund or
rollback. The certificate leaves symbolic reachability and placement at
the creation site as premises.

The mixed-caller audit has eight executions matching pinned Rust.
Lean checked four complete root receipts and the symbolic creation
boundary on each of the six executions that reached one. The report at
`target/tv-m2-final.s15vGl/check_caller_budgets/report.json` records
both evidence levels and has SHA-256
`11264e8ad6bb09c4a95abe53be1dc4f2b80820b6b41a6ea4a2aa424a15e43dd4`.

### Symbolic Amsterdam caller branches

The checker reads the emitted instruction boundaries and literal jumps to
find two branch segments. The first starts after the post-CALL MSTORE and
reaches CREATE or CREATE2 according to the symbolic selector. The second
starts after STATICCALL and follows the loop backedge to the next GAS or
exits to the first result store, according to the symbolic loop index.
The segment entry stack layouts are stated in the generator. The checker
derives the intermediate stacks, fetched opcodes, jump destinations and
exact execution charges from the emitted bytes.

For all symbolic stack words, journals, memory, returndata and meters, Lean
checks both edges of each branch. A funded segment passes the exact remaining
execution balance, reservoir and signed ledger to its continuation. A short
budget stops at the first unpaid instruction. Root settlement from that cut
restores its entry journal and settles the meter with zero execution gas.

| Segment endpoint | Execution gas before endpoint |
| --- | ---: |
| CREATE | 40 |
| CREATE2 | 44 |
| Repeated GAS | 65 |
| Loop exit store | 58 |

The serial audit matched pinned Rust on eight executions, including the
creation exhaustion and parent rollback cases. In each completed loop the
observed balance at the second GAS is exactly 65 below the first STATICCALL
resumption, with the other meter fields equal. Lean checked the six symbolic
branch and budget theorems and four concrete root receipts. The retained
report `target/tv-m2-cuts.4BpRoT/report.json` records the compiler, replay,
runtime and MIR fingerprints and has SHA-256
`cf2d9e573715c46a93cc24d4385fdd20603b5e22d2467a2765a5c7a9b5a1e6b6`.

The creation split also has a correspondence proof. Starting with the
selector in the stated live MIR local and EVM stack slot, the kernel steps
the lowered MIR through the masked switch. On either edge the first reached
MIR creation matches the emitted opcode, ordered input words, journal,
memory and returndata. The checker locates the switch, its selector local
and both creation blocks in the typed capture. The MIR observation spends
the same work budget as the direct MIR interpreter. The
[ABI theorem](#abi-entry-through-amsterdam-caller-settlement) derives this
cut from the first CALL reply and continues through terminal settlement.

The combined run records all eight Rust outcomes and the creation
correspondence certificate in
`target/tv-m2-matched-creation.YmDiMf/report.json`, SHA-256
`41ad210b91a3a5652ebc3ee8ad993ba928f4d7a9d386d39e49dafb5fd3c886a1`.
With the emitted selector mask at PC 48 changed from one to zero, pinned
Rust returns a different created address for selector one at execution gas
160,000 and reservoir 350,000. The changed bytecode still has valid local
debit proofs. Lean rejects its correspondence to the original MIR switch
because the branch predicates differ. The replay and checker output are in
the run's `changed-creation-guard` directory.

The repeated-call certificate proposes both paths from the captured MIR
control-flow graph. Lean checks the reply widening, index update and phis,
and matches the loop-exit store or next GAS to the emitted bytecode.
At GAS, a budget below two halts both sides. A funded sample charges two
execution gas and supplies the same request and arguments at STATICCALL.
The input is a matched post-call cut with a one-bit call reply and a live
induction index. The funded theorem reaches the call before its effects.

Both the two- and three-iteration captures matched pinned Rust on all eight
cases. Their reports record the normalized capture, runtime and binary
fingerprints, with SHA-256 values below.

| Capture | Report | SHA-256 |
| --- | --- | --- |
| Two iterations | `target/tv-m2-loop.lkzFrx/bound-2/report.json` | `5080b5096bb0f8e45d1ce7ac567ace6fd52ffa2205e2eee55a37af258d5c745b` |
| Three iterations | `target/tv-m2-loop.lkzFrx/bound-3/report.json` | `86cca2938920556bfe166e5692139eabc878aad1b0dc838b69354d1a98dbfa59` |

### Symbolic Amsterdam call preparation

The Amsterdam call model prepares the message from the execution meter,
journal, environment, memory and ordered operands. It restores the private
parent continuation after preparation. Lean proves that removing the
private stack tail and changing the continuation position and code preserve
the prepared message. The relation also checks actual child execution and
the effect of settling its reply. This covers the explicit gas operand of
CALL, CALLCODE, DELEGATECALL and STATICCALL.

The mixed caller checks the reached raw CALL and STATICCALL sites in the
typed capture. Their boundary theorems take matching frame state and
decoded operands as premises. The repeated-call certificate discharges
the operand premise for its funded GAS sample and instantiates the full
message agreement, including the child run and settlement. The first CALL
now uses a matching MIR derivation of its live frame from entry.

Pinned Rust matched all 21 Amsterdam message fixtures, all eight cases for
each loop capture, and the adjacent terminal gas budgets for both captures.
The reports include the compiler and replay fingerprints and the checked
call sites.

| Run under `target/tv-m2-call-preparation.KFVBpF` | Report SHA-256 |
| --- | --- |
| `messages/report.json` | `6f88f0ac5a25ef1238c32ecb9668872aacc1e90a5d820057819db274bdb409fc` |
| `bound-2/report.json` | `0868a4edc2df100abeb5aa5427310c7f9f84e9ebc4207aa7303cdb8bad40e551` |
| `bound-3/report.json` | `fdb7aa672c11547dfc4ed98865c7f00cf64b65750d2a787b048559fa34cffc38` |

### Symbolic Amsterdam bytecode entry

The checker follows the emitted dispatcher from PC zero, with empty stack
and memory. Lean checks the nonpayable guard, the calldata word read, three
memory stores, and both earlier GAS samples. For zero call value and at
least 72 execution gas, the proof reaches CALL with the derived memory,
operand stack, and remaining gas for any calldata. At lower budgets it
halts before CALL, keeps the state ledger, and spends the execution pool.
For nonzero call value Lean checks both an empty revert at a funded guard
and exhaustion at a short guard.

For the funded entry path, the checker follows the exported lowered MIR
from its dispatch entry. Lean checks each transition, derives the two MIR
GAS sites and proves that their pre-charge budgets equal the budgets from
the emitted path. The word results, ordered CALL operands, active memory,
environment and journal agree at the first CALL. The message agreement
there covers the prepared child, its execution and settlement, including
rollback. This proof admits any calldata, journal and reservoir for the
captured layout under the zero-value and entry gas conditions above.

The Amsterdam call interpreter also proves the continuation layout for
every resumed CALL, CALLCODE, DELEGATECALL and STATICCALL. A rejected call
or a settled child resumes at the following instruction with the result
word above the original stack tail. On the two captured callers this
derives PC 31 and the original calldata selector below that word.

The call operands give the input and output memory windows. Lean checks
both expansions and proves that copying the reply preserves their active
extent and that the resulting CALL flag is zero or one. For the mixed
caller the input stays inside 96 active bytes and the output expands to
128. The checker follows the resumed bytecode through the 14-gas initcode
store prefix and composes it with both creation branches. The call proof
supplies the memory extent and stack entering each branch.

The captured MIR continuation assigns the call reply to its `i1`, reads
it through the word conversion, stores the same initcode and takes the
selector branch. Lean checks these transitions from the actual reached
MIR instruction and caller state. Both creation cuts agree on the opcode,
operands, memory, returndata and journal with the corresponding emitted
path. The proof quantifies over the settled frame and uses the call
interpreter to derive the premises for both a rejected call and a child
settled with an arbitrary outcome.
Given the matching preparation equations for both children, Lean also
proves their executions equal and connects the logical child's reply
directly to the same captured MIR continuation and creation observation.

Both loop captures pass the symbolic MIR and bytecode entry proof.
Executable Lean and pinned Rust agree on all eight mixed cases and the
adjacent terminal budgets. Lean's kernel checks whole receipts for the
three exhaustion cases, the rejected value call, and entry budgets 19,
21, 71 and 72 with a 181-bit calldata word. At 71 gas the second GAS
halts. At 72 the caller samples zero and reaches CALL, which exhausts.
The reports also retain capture neutrality and the compiler and replay
fingerprints.

| Run under `target/tv-m2-mir-resume.BstcNO` | Report SHA-256 |
| --- | --- |
| `bound-2/report.json` | `d8e889b64f23bbf3a004409f9d0b8f2276933b59bb45fb1a5caad965f7a32c30` |
| `bound-3/report.json` | `78e45b522306e11988101664c96f5480f5d8bab7abcb459b651615930ee312e4` |
| `matched-creation.json` | `62db4f2603a7c0b88cfef7aaf1d9adc44ff924c3322b017ce3ce28505fc187a6` |

### Amsterdam creation continuation into the loop

The creation proof now carries the exact reached MIR machine, including
its SSA locals and cursor. On the emitted side, Lean derives the return
PC, preserved stack tail and expanded memory from CREATE and CREATE2.
These facts apply both to a rejected creation that resumes immediately
and after a child's settlement.

The checker follows the resulting bytecode to the first loop call. In
both captures the two creation paths charge 1 and 12 gas respectively to
reach the first GAS. PUSH charges 3 gas between that sample and SSTORE.
Lean checks SSTORE's stipend guard, execution and state debits, refill,
refund and journal update using the reached slot and sample. The funded
store leaves an execution-only path that charges 41 gas to the next GAS,
which supplies the first STATICCALL request. Both GAS proofs cover
exhaustion at the sample as well as a funded sample.

On the MIR side, the certificate applies the creation result, follows
the selected phi edge, and matches the first GAS result and the SSTORE
operands to the emitted path. On a funded SSTORE, the direct MIR journal
update agrees with the emitted write. The metered settlement supplies the
refund, as in the Amsterdam caller interpreter.

The loop-entry certificate starts with the same live MIR frame after the
funded store, including the metered journal. It derives the loop header
and conditional edge from captured MIR and carries all locals through
the parallel phi assignments. Lean checks the MIR fuel for those
assignments and the emitted execution debit through the second GAS.
If the post-store meter funds that prefix, the captured STATICCALL uses
the same requested gas, address, input and output ranges, memory,
returndata and journal as the emitted call. Its preparation and child
settlement agree for every child interpreter fuel. The continuation from
the first reply through all loop iterations and the final exit remains
open.

For a post-store budget below the prefix charge plus two, the emitted
continuation runs out of gas before or at the second GAS. Lean checks
that settlement restores the original journal, rolls back the state-gas
meter, and leaves zero execution gas. The original checkpoint can differ
from the journal after the store.

The replay compares the final outcomes and verifies that slot 7 contains
the first sample after success and returns to zero after revert. The
Lean execution trace also matches the certified PC and execution debit
on each segment, including the state-spill case.

The two serial replays each cover eight mixed cases, four entry budgets,
and adjacent funded and exhausted budgets for both terminal routes. The
reports fingerprint the compiler, replay executable, MIR and runtime.

| Run under `target/tv-m2-first-loop.2pexIZ` | Report SHA-256 |
| --- | --- |
| `bound-2/report.json` | `25071a1f60f5fe051c21809ef45882ac34832b4f36d030cf1962def8ce60fa94` |
| `bound-3/report.json` | `35d57e62a7e84feb266c9143d4e042887a8d6df49a69a895150dcab38c3fc1f0` |

Both captures also have a boundary run at root budgets 36,316, 36,318,
and 36,319 gas. The Lean trace locates exhaustion at PCs 124, 127, and
128 respectively. At the last budget GAS samples zero and reaches
STATICCALL. Pinned Rust confirms out-of-gas and storage rollback in all
six cases. The kernel checks the symbolic post-store exhaustion theorem.
The concrete boundary reports use executable Lean for the receipt
comparison. Whole-receipt kernel reduction at 36,316 gas exceeded the
240-second test limit.

| Boundary run under `target/tv-m2-first-loop.2pexIZ` | Report SHA-256 |
| --- | --- |
| `bound-2/after-store-replay/report.json` | `17ead78cb04e58afb3a74a55de0fb9aa60d8459ea6d9ce6bf725a7800a274a59` |
| `bound-3/after-store-replay/report.json` | `933129c38fd3e26486826534af5f74f23537b8597050c14ae302252067dd478d` |

### Amsterdam repeated-call continuation

The loop certificate starts from the reached MIR machine and the settled
STATICCALL frame. Lean derives the return PC and private stack tail from
the emitted call and applies its zero or one result to the actual typed
SSA destination. The resumed frame retains the settled journal,
returndata, memory, and execution gas. The proof covers immediate
rejection and a settled child. The same expansion windows preserve the
aligned memory domain for the next call.

Lean follows the induction update and parallel phis in the captured MIR
with all unrelated locals still present. The backedge consumes 15 units
of MIR work and charges 65 execution gas on the emitted prefix. When
that prefix and the next GAS are funded, the checked continuation
supplies the exact next MIR machine and the physical instruction,
execution gas, and meter. It applies the same call-preparation and
settlement agreement to another iteration. The exit edge consumes 17
units of MIR work and charges 58 execution gas. Both sides reach the
first output MSTORE with the same address and word.

The certificate uses the stated live induction word and aligned memory
of at most 64 KiB. The first-iteration proof derives the initial index
from the actual reached MIR state. Matching the first output-store word
also requires the live initial CALL reply. The remaining output stores,
SLOAD, and connection to the terminal proof are checked in the output
continuation below. `CallerLoopRun.proves` composes those results across
loop backedges and all execution meters in its admitted domain.

Both serial runs checked nine mixed cases, including an entered child
that reverts on empty calldata. The initial value-bearing CALL succeeds
and the loop calls return zero. Pinned Rust and executable Lean agree
that the outer caller succeeds and returns that zero in its last output
word. Both reports retain the entry and terminal gas boundaries, the
post-store exhaustion checks, artifact fingerprints, and the ABI and
bytecode capture-neutrality check.

| Run under `target/tv-m2-loop-reply.A1Rk4U` | Report SHA-256 |
| --- | --- |
| `bound-2/report.json` | `9c73c7299dfd97969d3948432073ba31c879f25d0128363cdabb877977720b7d` |
| `bound-3/report.json` | `fd67930bb650b9469e24cb3fede017c7642ca0ffac3ee912b49ea55e39ddda6a` |

### ABI entry through Amsterdam caller settlement

`CallerWholeRun.fromABI` connects the two entry GAS samples to the
first captured MIR CALL. It follows the actual CALL reply through the
emitted initcode store and `CREATE` or `CREATE2` branch. It checks the
creation operands, child run and reply, and then composes the captured
MIR creation phi, GAS and SSTORE with the recursive loop proof below.
At every reached cut the physical prefix fixes the next meter. The
theorem handles short prefixes, call and creation halts, an SSTORE
halt, and the loop and terminal exits. The nonpayable entry guard
either reverts or exhausts gas at its priced prefix.

The theorem quantifies over calldata, transaction value, journal,
execution gas, and the reservoir for completed interpreter runs. The
compiler's captured first-lowered MIR, emitted runtime, opcode table,
and supported layout define the admission domain. The checker derives
physical paths from the runtime and checks them against the reached MIR
machine. Its current mixed-caller shape has one initial value CALL,
two creation branches, and a repeated STATICCALL site. Unsupported
layouts remain outside this certificate.

`CallerWholeRun.fromMIRReceipt` ties the same theorem to an accepted
MIR receipt, including any checked nested captures. The nested
reentry checker checks the child at the reached code address, image,
and calldata prefix before settlement. [Nested reentry](#amsterdam-reentry-bound-to-captured-mir)

Lean 4.34.1 checked the original two-iteration caller and a fresh caller
with five iterations and CALL value 7. The creation and ABI
theorems depend on `propext`, `Classical.choice`, and `Quot.sound`.
Both captures preserved ABI and creation and runtime bytecode with the
capture hook enabled. Pinned Rust and executable Lean agreed on nine
mixed cases and 18 gas-boundary checks per capture. The fresh run checks
exhaustion before the fifth GAS, at that GAS, and at its STATICCALL at
37,047, 37,049, and 37,050 gas. The final return and revert are funded
at 37,374 and 37,375 gas. Lean rejects a changed SSTORE destination.

The reentry run checks the captured MIR at depth two and matches Rust
on callback commit, parent rollback, and root exhaustion. It also
rejects a stale image and a changed child storage destination.

| Report under `target/tv-m2-whole-run.TFT85F` | SHA-256 |
| --- | --- |
| `standard/report.json` | `3ed33b32a3ca509627bb1e7c1671812bad0b61d30e2441a497fbdefdd6257d95` |
| `fresh/report.json` | `d553a392f5ae945b9f2bf62526d55b074755381ddfedf7e70de65849896a977e` |
| `reentry/report.json` | `654e0750458d90944d14a0e42744b5ebb224269ecb4fa41ccfcde1d7b7e7e1e4` |

### Recursive Amsterdam caller replay

`CallerLoopRun.fromFirstCall` starts at the emitted first `STATICCALL`
and its matching captured MIR continuation. It derives the first MIR
request from the loop-entry phis and the emitted `GAS` sample. The input
frame has aligned memory within the checked call window and holds the
first CALL result, creation result, and selector in their live MIR
locals. The nonpayable path has zero transaction value.

`CallerLoopRun.proves` inducts over interpreter work. A funded backedge
preserves the three live values, evaluates the captured MIR phis, and
matches the next `GAS` and `STATICCALL` request. The message agreement
applies the same child execution and settlement to both preparations.
A rejected call resumes directly. An entered child resumes after its
actual work and reply. The exit checks the stop, output bytes, settled
journal and meter, using the captured MIR terminal execution when the
exit is funded. A short backedge or exit applies root rollback.

The theorem applies to any completed Amsterdam interpreter run at
these cuts and quantifies over execution gas, reservoir, and journal.
The Lean proof uses work only to justify recursion. The separate
interpreter lemma shows that increasing work fuel preserves a completed
outcome at the same meter.

`CallerAfterStore.continuation` starts immediately after a reached SSTORE.
It takes the earlier CALL and creation replies, an aligned creation
memory extent within the loop window, and a boolean first-call result.
It checks the captured MIR storage transition and derives the first
result, creation result, and selector locals from the reached MIR
state. The local MIR write retains its refund field. The priced
continuation uses the emitted Amsterdam journal and meter. The emitted
prefix and GAS sample determine the meter entering the first call,
which is then checked by `fromFirstCall`. A budget short in this prefix
or at GAS rolls back to the caller checkpoint. The ABI theorem uses
this result after checking the reached creation and storage steps.

The two- and four-iteration captures passed the kernel checks on the
pinned Lean 4.34.1 toolchain. The three exported theorems depend only on
`propext`, `Classical.choice`, and `Quot.sound`. Executable Lean and
pinned Rust agreed on nine mixed cases and 18 boundary budgets per
capture. Both runs checked ABI and bytecode equality with capture on
and off and rejected a changed storage destination. The four-iteration
run exhausts before GAS, at GAS, and at the next STATICCALL at 36,865,
36,867, and 36,868 gas. It checks the two SLOAD and two output-store
boundaries between 37,152 and 37,168 gas.

The strengthened storage theorem also checks the direct MIR storage
transition. The two-iteration version was rechecked against the same
capture in `bound-2-strengthened/CallerAfterStore.lean`. The
four-iteration run includes the strengthened theorem directly.

| Artifact under `target/tv-m2-after-store.R2XEbK` | SHA-256 |
| --- | --- |
| `bound-2/report.json` | `7b5adc3d3c34918f05ff8a96f9cbcc01436313b7c2900758de1f3b2e4b635b9c` |
| `bound-4/report.json` | `70e7f4c984ad6de73b8cd167a117cfbebcf02d61916ae9c49dac06eaba723b0a` |
| `bound-2-strengthened/CallerAfterStore.lean` | `31647ccc5dff30d9d5c9a6a6428c49fadc9172753c6d3f96538c2bb61ff4ac43` |

### Amsterdam output continuation from the settled loop reply

For the exit branch, the certificate carries the exact reached MIR
frame over four output stores and one SLOAD. It proves that the first
CALL reply, creation result, and selector survive the loop. It derives
the final reply word from the last loop phi and the active memory extent
from the STATICCALL output window. It assumes those three earlier live
words at the call and a pre-call memory extent within the output
window's 160 bytes.

The checker derives the emitted paths to and from SLOAD from the
runtime. Lean checks 12 gas for the initial stores and stack steps,
the slot's warm or cold read charge, and 15 gas through the last two
stores. The read uses the same current slot and warming in both models.
The resulting exact MIR frame and 192-byte output memory enter the
existing terminal proof. From a settled reply that selects the exit,
one theorem compares returned bytes and the final journal. It computes
the settled meter from the checked execution debits. It proves
exhaustion and rollback to the original checkpoint at every short
execution budget on the exit path. For the other branch, a separate
theorem checks rollback if the emitted backedge or its GAS cannot be
funded.

The pinned replay agrees with executable Lean in nine mixed cases per
capture and in the entry, loop, and terminal boundary runs. In the
two-iteration capture, 36,788 gas exhausts at SLOAD and 36,789 funds
the read before exhausting at PC 89. At 36,803 execution exhausts at
the final MSTORE, and at 36,804 it reaches the terminal test. The
three-iteration capture checks the same four outcomes at 36,970,
36,971, 36,985, and 36,986 gas. Rust confirms storage rollback at all
eight budgets. At 36,501, 36,503, and 36,504 gas both captures also
check exhaustion in the repeated prefix, at GAS, and at the next
STATICCALL respectively.

| Run under `target/tv-m2-output-tail.ZpyfAS` | Report SHA-256 |
| --- | --- |
| `bound-2/report.json` | `c3a97182f4fbe9117d5e630df38847d4bfedf31a58413a56a5e3a689fb9e97f3` |
| `bound-3/report.json` | `ccd95cad5015577befcb72aa64ac5c24878bb590d2b4c577775f8b92b63ffd2c` |

### Symbolic Amsterdam terminal settlement

From the cut after the final MSTORE, Lean matches the MIR selector test
and its returned or reverted bytes to the emitted terminal branches. The
certificate assumes the live selector and memory agree at that cut. The
192-byte output slice is already resident in word-aligned memory within
the model's memory limit. The physical prefixes charge 24 gas before
RETURN and 25 before REVERT for every admitted selector and meter.

For a funded suffix, Lean checks that success finalizes the current journal
and revert restores the original checkpoint while returning the revert data.
For an underfunded suffix, the first unpaid instruction halts, the journal
rolls back to the original checkpoint, and the meter settles with zero
execution gas. The checkpoint may differ from the journal at the cut.

Pinned Rust replay checks adjacent root budgets for each terminal route.
In the two-iteration capture, selector zero exhausts at PC 103 with 36,827
gas and returns at 36,828. Selector two exhausts at PC 146 with 36,828
gas and reverts with data at 36,829. The Lean caller checker finds the same
terminal outcomes and locates the emitted exhaustion PCs. The full report
`target/tv-m2-terminal.ip9rbt/bound-2/report.json` has SHA-256
`ed0960d3d576f45d052c0aa314ce0863479e462b91dc27170f68aa8d281b5b84`.
The three-iteration capture checks the same boundaries at 37,009 and
37,010 gas for return, and 37,010 and 37,011 for revert. Its report
`target/tv-m2-terminal.ip9rbt/bound-3/report.json` has SHA-256
`30f46075535d7457340e94e11b38c43bc18b8dae4f03178540d890ebff9a4073`.
Changing the emitted shift amount at PC 96 from one to zero turns a
funded return for selector one into a revert with the same bytes in pinned
Rust. Lean still checks the local debit proofs and rejects the terminal
correspondence to the original MIR. The control is retained in the
two-iteration run's `changed-terminal-guard` directory.

## Rebased coverage recovery

The serial recovery starts from the 2,228 captures in the rebased census.
It uses the same Rust 1.100 compiler and replay binaries and the same
archive, compiler input, compiler output, and capture ID fingerprints.
The 15-second evaluator retries include the public entry premises needed
for the selected ABI module proofs. Subsequent retries use 60 seconds for
the remaining MIR function proofs and 120 seconds for Morpho dispatch
and the remaining EVM IR checks.

| Original timeout group | Captures | Recovered | Unsupported after retries |
| --- | ---: | ---: | ---: |
| Solady WETH | 26 | 24 | 2 |
| OpenZeppelin ERC20Mock | 39 | 39 | 0 |
| Morpho Blue | 242 | 237 | 5 |
| **Total** | **307** | **300** | **7** |

The first retry verified 223 of the original timeout IDs. The longer
retries verified another 77. The join then contained 1,854 verified
captures, 374 unsupported captures, zero timeouts, and zero failed checks.
The seven originally timed-out captures still open have diagnostics for
ABI entry, allocation lowering, storage scheduling, and effects with
`GAS`.

The evaluator shares a module result only for the same raw capture pair,
target fork, and debug-revert mode. The Rust typed exporter and Lean
dead-argument certificate check every supplied function and its call
projection once. An outlined-prefix proof covers another site only when
both verified exports list that site's label and the capture uses the
proof's stack domain. The strict Morpho outline run checks all seven
captures and shares one receipt across the six outlined sites. The
changed-return regression loses the proof and the Rust replay observes
the altered exit.

The proof receipts are under `target/tv-rebase-recovery/`. The
`remaining-after-timeouts.json` index records the audit hashes, exact
capture IDs, and diagnostics for the 374 open captures.
Its SHA-256 is
`fc2477126b0cfdda359acfdbd9fce839cbb99732cdeef6ede8c77c6b49c62427`.

### Unsupported capture recovery

The next serial sweep used the original raw pair and capture ID for each
retry. Physical-entry certificates recovered 294 captures, including
all remaining early EVM CFG, block layout, compact PUSH and terminal
deduplication rows. These certificates check matching logical actions,
stack bounds and continuations from both entries. They retain the
shared-handler and physical placement obligations of the entry model.

The final targeted runs recover the ABI wrapper proofs and their composed
WETH and Morpho module certificates. Checked concrete memory reads resolve
the bytes-return free pointer. The storage scheduling proof compares
returned bytes across the five permuted loads over arbitrary aligned
initial memory within the 64 KiB direct MIR replay domain.

MIR CFG proofs can pair individual actions across block boundaries,
expose the false predecessor guard after scalar reuse, and retain both
loop index checks when only one side can discharge them. The liquidate
allocation certificate checks its callee graph in separate Lean modules
with a 4 GiB worker limit. The rebased Morpho block-CSE region checks the
constant-producing stack positions under the height bound from both
physical entries. Its shared replies and gas admission remain assumptions
of the region proof.

The ERC20Mock allocation wrap check uses a separate placement premise
under `--valid-heap`. Its compiler-provided heap floor is at most
`2^63`. Lean checks that adding the rounded shifted length cannot wrap and
that the uint64 cap remains live. Actual backend placement must establish
the floor bound. The other scoped proofs retain their initialized-heap
or stable funded-child policy.

| Contract | Captured | Default certificates | Scoped certificates | Without a certificate |
| --- | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 330 | 0 | 0 |
| OpenZeppelin ERC20Mock | 373 | 371 | 2 | 0 |
| Morpho Blue | 1,525 | 1,515 | 10 | 0 |
| **Total** | **2,228** | **2,216** | **12** | **0** |

Every one of the original 307 timed-out IDs now has a certificate. The
joined audit has zero timeouts, failed checks, and counterexamples. All
65 MIR ABI lowering, 73 dispatch lowering, 116 egraph, and 10 EVM IR
block-CSE captures verified in default modes. The scoped certificates
cover five MIR memory-DSE, three MIR CSE, one MIR check elimination, two
EVM IR late-word, and one EVM IR early peephole capture.

Rust 1.100 replay matches the pair's complete observations for four
ERC20Mock storage-length examples and three Morpho `extSloads` inputs.
It also matches success, revert, and the remaining gas on the two
assembled Morpho block-CSE examples with the same runtime immutable
word. These are concrete replays. The Lean certificates establish the
symbolic claims under the assumptions recorded in each receipt.

The join retains the rebased compiler, replay, archive, input and
output fingerprints. Each recapture compared its ABI and creation and
runtime bytecode with capture disabled and enabled. The report records
the SHA-256 of each component audit, whose checker versions and proof
budgets can differ.

| Artifact under `target/tv-rebase-recovery/` | SHA-256 |
| --- | --- |
| `coverage.json` with all per-pass counts and input fingerprints | `ac57c6cfb1e7e02679b2d8a4e231e6c9433b1e8015d9dec130dbfdd71d4fa96e` |
| `remaining.json` with the 12 scoped receipt bindings | `df9170754b7a316d22316b65f1c5c0434413d8d34e2f1dc2e06dfdab80768e3d` |
| `rust-replay.json` with nine concrete comparisons | `5c19f66d91da672e35d46bc22c34f25b35ffe2977da21eeebaaf0182dd64e008` |

## ERC20Mock storage-write gas boundaries

The earlier `block-layout` order moved a label push and jump from after
`mint`'s second `SSTORE` to before it. The warm fixture exposed an
11-gas increase at the storage stipend check. Rust replay succeeded in
the original image and exhausted gas in the reordered image for entry
budgets from 2,917 through 2,927.

Gas-mode layout now preserves an existing hot fallthrough from a
storage-writing block into a shared join. The ERC20Mock regression
checks the first complete `block-layout` pair from physical entry.
Lean checks Cancun gas refinement for the symbolic `mint` and `burn`
routes, including storage prices, the sentry checks and rollback.
The Rust 1.100 replay compares both assembled images at the measured
boundaries. The compiler also emits the same ABI and bytecode when
only the capture hook is toggled.

| Fixture | Minimum before layout | Minimum after layout |
| --- | ---: | ---: |
| Cold `mint` | 29,209 | 29,209 |
| Warm `mint` sentry | 2,917 | 2,917 |
| Cold `burn` | 12,175 | 12,175 |
| Warm `burn` sentry | 2,994 | 2,994 |

The `target/tv-ci-layout/mint-replay.json` receipt binds both images and
both Rust binaries. Its SHA-256 is
`a349c5ec578d90fcc0d09eb9490a4207f1d1e30b23b02c5e0f9437fad5817901`.

Rust replay of the final emitted ERC20Mock runtime reaches warm `mint`
success at 2,906 gas and exhausts gas at 2,905. It also succeeds at 2,917
and 2,927, the endpoints of the earlier regression. The final runtime
needs 29,198 gas for cold `mint`, 12,175 for cold `burn`, and 2,994 for
warm `burn` on the same fixtures. The final-bytecode receipt is
`target/tv-ci-layout/mint-final-replay.json` with SHA-256
`69b701cf56017f2af7df67c6654ff362705d530aca3d6f91baecfd3993667fd4`.

### Effect on the original pinned corpus

The [refreshed pinned corpus baseline](docs/pinned-corpus-baseline.md) includes
StatefulRoutes, with current proof results and per-pass counts for all four
contracts.

Recapturing the three pinned contracts checked that toggling capture
preserves their ABIs and creation and runtime bytes. The layout change
preserves all three ABIs. WETH also keeps its bytecode and capture IDs.
ERC20Mock and Morpho Blue have new bytecode and EVM IR capture IDs.

| Contract | Captures | Identical IDs | New IDs |
| --- | ---: | ---: | ---: |
| Solady WETH | 330 | 330 | 0 |
| OpenZeppelin ERC20Mock | 368 | 225 | 143 |
| Morpho Blue | 1,524 | 956 | 568 |

The earlier 2,228-capture proof audit is bound to its prior artifacts.
The recapture inventory gives input and output hashes and new IDs per
pass. It is saved as `target/tv-ci-layout/recapture-pinned/results.json`
with SHA-256
`2ce552e84666070020807f89b1cafa3f581fd3166f870c322afb7cd0b0aa9f37`.

## Expanded StatefulRoutes proof closure

The serial strict run used Rust 1.100.0, Lean 4.34.1, seed 0 and a
90-second budget per prover invocation. It verified all 73 captures
from the original expanded corpus, up from 45. The input, capture IDs,
ABI and creation and runtime bytes match the previous expanded run.
Capture on and off also produce identical compiler output.

| Layer | Verified | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: |
| MIR | 40 | 0 | 0 | 0 |
| EVM IR | 33 | 0 | 0 | 0 |

The kernel checked initialized typed fields, modular cursor induction
with the index and guard retained, 160-bit call and code-size addresses,
guard reachability and panic payloads, the ABI array and address decoder,
and the terminal array-and-word scratch encoder. The EVM peephole recovered
the inherited literal from physical stack entry. The cyclic
certificates compare the state, GAS and message requests under shared
handlers. Physical gas and child funding remain outside those MIR
certificates. The scratch encoder assumes the semantic work budget and
available MCOPY, and keeps its reads and writes in order when regions
alias.

Pinned Rust replay checks callback commit, rollback, rejection of
noncanonical addresses and truncated array data on the final runtime.
It also confirms the changed return bytes when the lowered scratch
encoder is mutated to store a different scalar. The kernel refuses
the mutated encoder's symbolic certificate.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `99c0eba6f48497b0ef28900a2ca9f169eba3b4057c4a0ea99a77d6917605dcaf` |
| Replay runner | `58121917c2070eeeeab20d6f78aa84984f07ef0b9fcd6e5513d7ec493e586e23` |
| Stateful input | `f5345069cad40e42e410d0b1557b1acd3acf51e0e1102e22ab8b475cbe25615e` |
| Stateful output | `5322eaf19402b77fbc90275c989c2a1e3786cf7995209af38dd54fb9c32f778f` |
| `target/tv-ci-layout/stateful-verified/results.json` | `5c3800e60a1356379aa6cc62a171a49bd227a3cec6273a3b0161789963199fb6` |
| `target/tv-ci-layout/stateful-verified/per-pass.json` | `b3284175d1133975405a110a4d3d273a77bde1982692711463454a67df98d328` |
