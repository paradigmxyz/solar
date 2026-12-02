# MIR architecture

MIR keeps typed values and function calls through optimization. The backend
receives scalar values after progressive lowering, then schedules them onto the
EVM stack. These boundaries serve different purposes: maintaining SSA is a
correctness requirement for every transform; choosing a physical representation
is a late lowering decision.

## Value types and conversions

SSA values use integers (`iN`), opaque pointers, structs, or slices. A pointer
names the location it points into: `ptr<memory>`, `ptr<calldata>`, or
`ptr<returndata>`. It carries a 256-bit address without implying validity or
heap provenance.
Memory objects are `ptr<memory>` values too, accessed with ordinary instructions:
every word access is a load, a store, or `mstore8`, and every bulk copy into
memory is a copy. One load, one store, and one copy instruction cover every
location, storage and transient storage included, and each prints as the opcode
its location selects: `mload`, `calldataload`, `returndataload`, `sload`, or
`tload`; `mstore`, `sstore`, or `tstore`; and `mcopy`, `calldatacopy`, or
`returndatacopy`. Storage and transient accesses take a slot word. Like an LLVM
load from `ptr`, an access takes a pointer into the location it reads or a raw
`i256` address, and so does every memory range operand of `keccak256`, `log`,
the calls, `create`, and raw `return` and `revert`. `lower-evm-shaped` erases
pointer types: every pointer becomes the word it holds, and the casts between
the two disappear. A field or element access is a `ptradd` and an access at the
result; analyses decompose an address through its `ptradd` chain.

`ptradd p, n` adds an unsigned byte offset to `p` and keeps its pointer type.
The sum wraps at 256 bits, just as the lowered EVM `ADD` does. Assembly can
forge object pointers or lengths, so an index that passes a length check can
still leave the allocation or wrap below its header. Alias analysis must prove
bounds separately before assuming either ordering or allocation disjointness.
Assembly's raw arithmetic uses `add` on words instead. A fixed array or struct
has no length word, so field or element `i` is the word at `ptradd v0, 32 * i`, and at
`ptradd v0, shl i, 5` for a runtime index. A dynamic memory object (`bytes`,
`string`, `T[] memory`) is a `ptr<memory>` to its length word, which assembly can
read and rewrite: `mload v0` reads the length, the payload starts at `ptradd v0, 32`, and
element `i` of a word array is the word 32 bytes past `ptradd v0, shl i, 5`.
Where a slice value is needed, `make_memory_slice` pairs the payload pointer
with the length; `extract_value` projects its pointer (field 0) and length
(field 1) as it projects struct fields, and calldata and returndata slices work
the same way, with a `ptr<calldata>` or `ptr<returndata>` pointer. At the
calling convention a slice's pointer travels as a word.
An `i256` carries 256 bits and does not imply heap provenance or non-wrapping
address arithmetic. Signedness and ABI encoding rules belong to operation and
layout metadata. `void` denotes no function result.

Memory pointers are never null. Every `ptr<memory>` that the compiler creates or
stores in a memory object addresses a real object: an allocation, or the zero slot at
`0x60`, which holds the empty `bytes`, `string`, and `T[] memory`. A default
value is the zero slot or a default object, never a zero word, so defaults, `new`,
`delete`, ABI decoding, and copies from storage or calldata fill every reference
field and element, and code that reads a pointer follows it without a zero test.
Assembly that stores any other word in a pointer slot leaves the memory model, and
the compiler follows that word as `solc` does.

Integer types are `i1` and byte widths `i8`, `i16`, …, `i256`. Solidity
`uintN` and `intN` both become `iN`; signedness belongs to the operation.
Every integer is a clean bit pattern with no set bits above its width.
Arithmetic wraps at that width, shifts saturate, and division follows EVM's
zero-divisor semantics. Checked Solidity arithmetic retains its explicit
width and panic behavior.

`lower-integers` legalizes narrow arithmetic and conversions to `i256` before
EVM-shaped MIR. It materializes masks and sign extension as MIR operations,
then `integer-cleanup` removes masks proved redundant by dominating range
checks, and scalar passes simplify the remaining operations before stack scheduling. `i1` remains
the branch condition type.

Source bindings exposed to inline assembly use explicit `i256` carriers where
raw upper bits must survive copies and internal calls. Typed Solidity uses
convert these carriers to their native types. ABI and memory layout metadata
retain signedness and storage widths independently of SSA types. Layout
metadata spells scalars with Solidity names, `uintN`, `intN`, `bool`, `address`,
`bytesN`, and `function`, as in `checked_add int64`, `abi_params=[uint8]`, or
an `@immutables` entry `owner: address`; only SSA types use `iN`. An ABI input
layout names each nested shape that it repeats and that itself holds an
aggregate where the shape first occurs, and refers to that name after it, as in
`abi_decode [tuple<$0 = tuple<array<_, uint256>>, $0>]`, so the text grows with
the number of distinct shapes rather than with the paths through them.

Every `i1` is zero or one. Branches and select conditions require `i1`;
compare a word with zero using `eq value, 0` or `ne value, 0` before branching.
These are the canonical MIR zero tests. `ISZERO` exists only in EVM IR.
Addresses use `i160`; every value fits in 160 bits. Conversions follow
[LLVM's integer and pointer cast semantics](https://llvm.org/docs/LangRef.html#conversion-operations)
and use `opcode source-type value to destination-type`:

- `trunc i256 value to i160` keeps the low 160 bits.
- `zext i160 value to i256` widens with zero bits.
- `sext i160 value to i256` widens by copying the sign bit.
- `ptrtoint ptr<memory> value to i256` exposes a pointer's bits; narrower results truncate.
- `inttoptr i256 value to ptr<memory>` interprets integer bits as a pointer.

`trunc i256 value to i1` keeps only the low bit. Use `ne value, 0` for
nonzero truth conversion. Pointer casts establish no validity or ownership. Phi
inputs, struct fields, arguments, and results must match their declared types;
equal storage width does not permit an implicit conversion.

Every operation declares its operand contract in the operation schema. The validator
checks those contracts, dependent result types, builtin and function signatures,
aggregate layouts, and terminators. Phase transitions and the backend boundary run
full validation, including SSA and constant widths. Builders emit conversion
instructions; parsing and validation never repair mismatched types. Optional
result annotations such as `v0: i256 = caller` preserve the legalized type of
producers whose default result is narrow.

Solidity booleans and addresses whose raw bits can be observed by assembly travel as words
across source-function calls, source-variable joins, and immutable storage.
This includes loop phis.
Mixed narrow-integer/`i256` joins widen the narrow input without normalizing the word.
Logical operations convert those words to
canonical booleans. This keeps the MIR invariant without changing the bits
that source assembly can observe. Other immutables keep their source layout,
so an `address` immutable loads as `i160`. Immutable encodings may shrink only
when every assignment proves that all stored bits fit the shorter encoding.

## Phase model

The two representation phases and checked backend boundary are implemented.
Shared instruction effects, checked arithmetic, conditional checks, revert payloads,
and precompiles now use the phase boundary. The remaining builtin families are described below.
The CFG and aggregate contracts below also describe implemented behavior.

Use two stable MIR representations, `semantic` and `lowered`, followed by the
existing EVM IR. Keep one set of MIR data structures. Optimization history is
pipeline state, not an IR phase: running SCCP does not change which instructions
or types a module may contain.

| Representation | Contract | Main work |
| --- | --- | --- |
| Semantic MIR | Typed SSA, structs, slices, object references, semantic builtins, ordinary function calls; ABI and storage layouts remain explicit data. | Inline and specialize small functions, propagate constants, promote frame slots, simplify aggregates, remove redundant checks and memory/storage work. |
| Lowered MIR | `i256` and `i1` SSA (pointers become the words they hold), explicit routing and ABI code, physical memory accesses, lowered call signatures, backend-supported operations. No semantic builtin or unresolved layout remains. | Simplify exposed scalar code, remove redundant loads/stores, optimize generated loops where profitable, prepare scheduling. |
| EVM IR | Scheduled blocks with physical stack operations and explicit control transfers. | Target peepholes, sharing, outlining, layout, then assembly. |

`lowered` does not mean scheduled: SSA values, phis, functions, and calls survive
until the scheduler. Label addresses, immutable references, and proven static
allocation addresses may remain as a small, explicitly verified set of backend
placeholders. A remaining allocation must not hide an unlowered runtime check,
initialization, or free-memory-pointer update.

The pipeline should have named groups with visible entry and exit contracts:

```text
HIR -> semantic MIR
    -> semantic optimization
    -> expand builtins, ABI, and dispatch
    -> bounded cleanup of the exposed code
    -> lower aggregates, frame slots, storage addresses, and memory layouts
    -> place/coalesce allocations, then expand allocation and copy operations
    -> verify and enter lowered MIR
    -> scalar and memory optimization
    -> scheduler -> EVM IR optimization -> assembly
```

These are responsibilities and dependency constraints, not a benchmarked new
pass ordering. The conversion may contain several named passes and local
cleanup steps without introducing another stable phase. The gas pipeline runs
CSE and range-check elimination after aggregate expansion. Repeated dominated
loads go first; the check elimination folds checks that forwarding exposes.
Before storage DSE, a storage-only CSE mode
forwards each exact `sstore` and `tstore` word to later reads of that slot in
both optimization modes, so packed read-modify-write stores reach DSE as word
expressions. A read stays when the earlier read of its slot has no later use,
so forwarding never extends a loaded word's lifetime. Storage DSE also removes
overwritten `tstore`s: a revert discards transient writes, while a return, stop,
or call leaves them readable by a re-entrant `tload`. ABI expansion can create object operations
and aggregate results; flatten structs before lowering memory objects, and keep
allocation identity until placement has finished. Any newly introduced helper must pass through the remaining required
lowerings too. Expansion must not leave a high-level operation behind merely
because it was created after that operation's lowering pass ran.

During conversion, mixed operations remain subject to the general SSA and type
verifier. The phase stays `semantic` until full conversion succeeds; this phase
permits primitive operations as well, including those from inline assembly.
Passes inside the conversion use explicit local preconditions. Add a third
stable MIR phase only if an independent consumer needs a verified intermediate
representation. A pass name or useful dump point alone does not justify one.

### Preserve builtin semantics through frontend lowering

HIR lowering should evaluate operands, resolve types and layouts, and emit a
semantic operation for each runtime builtin. Builtins can stay opaque to
passes that do not understand their internals while still exposing signatures,
effects, and constant-folding rules. `ICall` targets distinguish function definitions
from typed builtins. Require, conditional checks, checked modular arithmetic,
ERC-7201, and returndata capture pass evaluated values in the ordinary argument
list. The builtin identity carries
only static specialization data; runtime values never live in the callee.
Specializations print in angle brackets, including empty `<>` for fixed targets.
Return signatures come from the callee. Expansion adds no runtime call overhead.

ABI encoding/decoding, memory-object accesses, abstract allocations, checked
arithmetic, packed encoding, and precompiles follow this approach.
`lower-arithmetic` expands checked word operations and exponentiation loops.
Loop analysis recognizes checked unsigned word recurrences and affine
expressions without removing their checks. When a checked update must stay live,
strength reduction adds at most one scaled address counter; extra plain-add or
per-field counters can cost more than the arithmetic they replace. LICM also checks
for exits hidden in semantic instructions before using a trip bound to move a load.
Signed and narrow recurrences remain conservative.
`lower-builtins` expands precompile buffers/calls and packed encoding, which also
implements `bytes.concat` and `string.concat`. Packed arguments retain scalar
widths and owned array layouts; length reads and packing loops run after
argument evaluation. Packing checks each array
extent before entering its loop; the loop bound then proves that element offsets
need no further overflow checks. Both bytes results and
scratch hashes share the encoder. Solidity `addmod` and `mulmod` retain their
zero-modulus panic until conversion; their Yul counterparts keep native zero
semantics. Runtime `erc7201` retains the namespace object and hashes the inner digest in
scratch memory, while a literal namespace folds directly to its constant slot. Storage bytes loads retain
header validation, allocation and copying as one operation. Header reads keep
`sload` visible to storage and loop passes; a separate validation operation
retains its encoding check when the word is unused. Hashed storage-data clearing
retains its slot and half-open word range as one storage-writing operation;
builtin conversion emits the loop before physical address hashing. Stores from
memory bytes objects retain header validation, tail clearing, and copying as
one storage-writing operation that reads the source object. Literal assignments
to state variables, fields, and indexed entries retain their bytes as an owned payload,
including hex literals, and need no source-memory reads. Both
forms share the clear helper created during builtin conversion; literal
expansion writes known headers and padded words without allocating memory.
Repeated short literals share their validation, cleanup and final write in a
helper. Each caller reads the old header so prior storage writes can still
forward into that read.
Dynamic storage-array loads retain scalar element widths, signed/fixed-bytes
encoding, enum bounds, and bytes-element identity. Conversion allocates and
copies the array, sharing the bytes loader across bytes elements and direct
loads. Nested array and struct layouts still use their existing lowering paths.
Storage promotion uses shared read/write effects to reject opaque accesses
it cannot redirect through promoted values.
`lower-checks` expands typed panic and revert checks into branches and shared
payloads, preserving source origins and the selected debug revert strings.
Require keeps evaluated payload arguments in MIR and encodes them only on failure.
Payload reads retain prior memory stores, including stores to nested child objects.
Range-based check elimination learns facts from these operations before expansion;
constant checks fold only when they pass. Revert outlining runs after check and
builtin expansion, before checked arithmetic expands.
Every call to an address that sends bytes and reads at most one word back is an
`extcall`: the low-level calls, `send` and `transfer`, and the `ecrecover`,
`sha256` and `ripemd160` precompiles. Its result is the success flag, and a failed
`transfer` or precompile call reverts with the returndata in an explicit branch after it.
Its policy prints as keywords after the mnemonic, in this order: `static` or `delegate` for the
call kind, and `word` when the callee leaves a 32-byte word in scratch memory for the caller to
read. Everything else follows from the operands: the expansion zeroes the word first unless the
callee is the constant `sha256` or `ripemd160` precompile, which writes all 32 bytes, and an
`extcall` without a gas operand always reserves the callee's account creation in its pre-EIP-150
default gas.
The operation retains its address, an optional bytes input or memory slice, and
evaluated gas and value options. Its external-call effects invalidate account
observations and storage reads even while the call remains opaque. Conversion
exposes the input range and computes any pre-EIP-150 gas reserve; the one
emitter that does so also serves the external calls the frontend emits itself.
A separate returndata capture operation allocates a fresh bytes object at its
original position, before another call can replace the returndata. External calls
encode their arguments before checking for target code; even an empty selector
buffer can fail allocation, so the code check cannot bypass encoding. Static calls
read storage; call and delegatecall may also write it.
Jump threading collapses a phi-only branch when a single unconditional predecessor
remains and the phi has no outside uses, exposing nested short-circuit checks
without another pipeline iteration.
After representation lowering, `branch-simplify` folds repeated SSA conditions
established by a sole incoming edge. It retains intervening instructions and
updates phi inputs through the CFG edit API. This avoids keeping loop bounds
checks and their spill homes after an earlier branch has proved the bound.
Block merging and terminal sharing remain with the backend at this stage.
The final scalar/check cleanup group runs after these conversions; the semantic
operation still counts as control flow when inlining estimates its expansion.
Array push/pop and Solidity-level call preparation remain to migrate.
Yul word operations already express their complete semantics and need no extra
opaque wrapper. Type-only builtins can disappear, and genuine constant results
can fold without constructing a runtime implementation.

For example, keep the following operations visible together until a MIR combine
can choose whether to allocate or use scratch memory:

```text
bytes = abi_encode(layout, values)
hash = keccak_bytes(bytes)
```

The frontend currently recognizes some ABI/hash combinations from HIR syntax.
Moving that combine to MIR lets it see through calls and value substitutions.
Eliminating the allocation still requires proof that its identity, contents,
free-memory-pointer movement, and memory expansion are not observed elsewhere.

Preserve evaluation order and failure semantics explicitly. `require(condition,
message())` evaluates `message()` even on success; only failure-path encoding
may be deferred. Checked arithmetic and ABI validation can revert even when
their result is unused. Keep those checks as semantic effects until proved
redundant. Low-level calls and precompiles retain their gas, returndata, and
failure behavior. `extcall`s carry external-call effects before expansion, so
loop motion cannot reuse an older return-data size across them. Solidity's
checked division and Yul's division by zero must not share a folding rule that
changes their distinct semantics.

Aim for one typed body per source function, with external entries represented
by interface declarations. ABI lowering owns decoding, validation, encoding,
and dispatch wrappers. It may fuse or specialize a wrapper/body pair when that
saves runtime work; the representation must not require an extra runtime call.
Move existing frontend exceptions for external arguments into explicit decode
or validation operations, preserving validation required even for unused
arguments. Constructor, fallback, receive, and internal entry behavior need
separate regression coverage during that migration.

A phase verifier cannot infer whether raw arithmetic came from Yul or an eagerly
expanded Solidity builtin. Enforce the frontend policy through its construction
APIs and HIR-to-MIR fixtures as well as the phase checks.

### Make phase transitions checked boundaries

Every pass uses one `MirPass::run_pass` entry point returning whether the module
changed. Passes emit diagnostics through the session; an error stops the pass
manager and custom pipelines. Keep `run_pass` last in each trait implementation.
The canonical pipeline arrays are private to the pass manager.
`abi_wrapper` marks an explicit entry ABI; it is verified independently of the
module phase. Once `lower-dispatch` builds `entry`, no function carries an entry or ABI
attribute (`selector`, visibility, mutability, `abi_wrapper`, `receive`, `fallback`, the ABI
layouts, or proved array element widths) and the verifier rejects them. The module roots are
`entry`, whose tail calls name the runtime entries, and the constructor, which the module
records and the text marks with `[constructor]`. The final phase uses a shared legality
check, and runtime codegen requires an immutable `LoweredModule` view.

Define one legality implementation for instructions, types, function signatures,
terminators, and module entries. Use it both when completing conversion and when
accepting lowered input for codegen. Match instruction variants exhaustively so
adding an operation requires a legality decision. Check semantic attributes and
backend placeholders as well as opcodes; inspect all retained definitions, not
only the ones that happen to have consumers.

Make the phase field private to parsing and checked transitions. Advance it
only after verifying the destination contract, with monotonicity enforced in
all builds. Parsing an `@phase` header declares a contract to verify; it does
not prove that contract. Required conversion emits a diagnostic on failure, and the pass manager stops
only that module's pipeline. The pass records the emitted error in its pipeline state;
errors from concurrently lowered contracts do not truncate this module. Preflight
unsupported cases before editing where practical. Otherwise discard the failed
compilation's module; do not publish a partially lowered module as successful
or clone every module just to provide rollback.

Check the phase contract at each stable boundary in all builds: the routing
entry, ABI wrappers, word types, and instructions that must be lowered by then.
A skipped lowering stops the pipeline in every build. Keep full SSA, dominance,
CFG, call, and type verification after each changed pass and at phase
transitions in debug builds and with `-Zvalidate-ir`; validate untrusted
textual MIR fully at ingress. The backend should receive a verified immutable
view after the last MIR pass, so a phase label cannot bypass checking and later
mutation cannot silently invalidate the checked view. Keep full validation
costs out of every release pass invocation.

Optimization passes preserve the current representation. Required lowering
passes declare their input requirements and fail clearly when a custom pipeline
violates them. Optional optimization being disabled must never suppress a
required conversion. Individual lowering passes remain available for UI tests
and dumps; only the complete checked conversion promises `lowered` output.

### Separate effects from permission to transform

`EffectKind` is a coarse single category. The codebase also has precise ModRef
queries, bounded interprocedural footprints, allocation/capture facts, and
pass-specific rules for memory expansion and execution guarantees. Retain that
precision and expose a shared semantic interface; a larger single effect enum
would still fail to describe operations that both read and write several resources.

| Query | Required facts |
| --- | --- |
| What can this operation access? | Read/write footprints for memory, persistent/transient storage, immutables, and mutable environment or returndata state; widen unknown accesses conservatively. |
| Can it disappear if unused? | Observable writes, failure/termination, allocation observations, and other required behavior. An unused result is insufficient. |
| Can an earlier result replace it? | Equal operands, stable read dependencies, and compatible identity and observable behavior. |
| Can it execute earlier or on another path? | Dependency ordering, guaranteed execution or a proof of safe speculation, failure behavior, and gas profitability. |
| Can it be duplicated or rematerialized? | The preceding facts plus allocation identity and repeated execution cost. |

Use small derived properties for context-free behavior, backed by the existing
alias and call-summary analyses for footprints. Before layout lowering, use
object identity and field/element accesses where proven; raw pointer or assembly
accesses must conservatively alias unless a disjointness proof exists. Allocation
provenance uses shared CFG cycle facts to distinguish joins from loops. Data
pointers retain a proven lower bound from their object, so writes to allocation
contents do not appear to reset the free-memory pointer. The sum of an allocation's
pointer and size, marked `alloc_ptr`, keeps the bound of the pointer, since a wrapped
sum is checked or unreachable. Raw pointer conversions
still need a proof that they avoid reserved memory. An access beyond a proven
fresh allocation can overlap other heap objects while retaining its heap region;
loop allocations lose their distinct site identities after a possible pointer
reset. Region labels describe layout and do not prove disjointness from raw
addresses; CSE, memory DSE, and PRE require address or allocation proofs. Semantic
object stores and copies also invalidate allocation provenance when their destination
may reach reserved memory. An object layout alone does not establish ownership. Do not
attach heap-allocated effect records to every instruction. Unknown calls remain
conservative; known intrinsics expose their summaries without expanding their
implementation.
Slot hashes declare their scratch writes, including the writes hidden inside
storage-bytes stores and clearing. CSE can reuse a fixed-width slot hash only
while both its input and written memory remain unchanged. Variable-width hashes
need the physical alias proofs available after lowering. DCE retains their writes,
and motion cannot speculate them onto a new path. Access summaries bound possible
reads and writes; DSE requires an unconditional store to prove an overwrite.
DCE, CSE, and LICM use shared derived deletion, commoning, and speculation
properties. Internal-call summaries include failure, divergence, and external
termination. Compute them only for called functions, including tail-call targets;
uncalled bodies need no interprocedural summary. DCE removes unused calls only
when these summaries prove normal termination and no observable effects. Recursive calls and possible CFG cycles
remain conservative. `msize` is an opaque memory read: it is never commoned or moved, DSE keeps the
writes it may see, and it promises no exact value. A gas read, `gas` or the implicit read of
a precompile or an `extcall` without a gas argument, is never commoned, speculated, or moved and
stays in order with other gas reads. It holds back no memory or storage access: DSE, CSE, load
PRE, and LICM delete, forward, merge, and hoist them across it, so it promises no exact value
either; only instruction scheduling still keeps work on its side. Storage promotion skips a loop
that reads gas, since the loop may stop on it and a deferred store could then run out of gas.
Before EIP-150, a call that forwards the gas left pays its own memory expansion out of a small
reserve, so like `msize` it keeps the writes before it.
As in solc, unused storage/account reads and normally returning calls containing
only those reads may disappear, including their implicit access-list warming.
Optimization preserves required effects rather than exact gas consumption.

Track changing observations such as `gasleft`, returndata, balances,
and the free-memory pointer separately from stable inputs such as calldata.
An EVM memory read can expand memory. A mathematical operation can be too costly
to hoist onto a path that never executed it. Keep semantic safety and gas/size
profitability as separate decisions, including the existing guards against
speculating expensive loads out of zero-trip loops. Do not import LLVM's
undefined-behavior assumptions into Solidity checks or raw EVM operations.

Correctness properties belong in operation semantics or verified analysis
results. They must not depend on retaining optional source/debug metadata.
EVM rewrites choose the same instructions with or without debug capture, then
carry representable function events onto retained operations or drop them.
`validate_abi validator, value` keeps a source ABI validation obligation explicit
in the operand graph, including unused calldata struct fields. Its rule specifies
unsigned width (`uintN`), sign extension (`intN`), left-aligned padding (`bytesN`),
`bool`, or an enum bound (`enum N`). Raw external-function words use `bytes24`;
normalized function values use `uint192`. A clean normalized value does not prove
the discarded padding was clean. ABI lowering discharges the marker only when
entry decoding or a typed internal body supplies the validation contract. The
checker must establish canonicality on each reached path; the marker neither
assumes it nor adds a runtime guard. This obligation round-trips through MIR text
and cannot cross the lowered boundary. Keep genuine layout proofs and allocation
semantics explicit; do not discard them as mere optimization hints.

### LLVM and MLIR lessons

LLVM recommends intrinsics for call-like extensions and gives them memory
properties and folding rules. This supports keeping a builtin compact without
making every pass understand its expansion. See
[Extending LLVM](https://llvm.org/docs/ExtendingLLVM.html).

MLIR's full dialect conversion succeeds only when every operation satisfies the
conversion target, including dynamic legality constraints. Use that rule for
our stable boundary without adopting a dialect registry, generic rewrite
engine, or rollback framework. Its effects model also separates resource
accesses from speculation; byte ranges and alias proofs remain separate
analysis concerns. See [dialect conversion](https://mlir.llvm.org/docs/DialectConversion/)
and [effects and speculation](https://mlir.llvm.org/docs/Rationale/SideEffectsAndSpeculation/).

LLVM's SelectionDAG pipeline combines operations before legalization and again
after type and operation legalization. Follow that placement principle: lowering
exposes new optimization work. It does not imply rerunning the entire expensive
MIR pipeline after every expansion. Reuse analysis caches across pipeline
groups when their dependencies survive, and invalidate them when expansion
changes calls, memory effects, or control flow. See the
[code generator](https://llvm.org/docs/CodeGenerator.html#selectiondag-instruction-selection-process).

### Migration and acceptance

Implement the changes in independently reviewable steps:

1. Share legality checks and separate conversion failure from pass changes.
   Group the existing pipeline without reordering it; keep bytecode identical.
2. Consolidate effect queries and migrate DCE, CSE, and LICM consumers before
   introducing additional opaque operations. Preserve existing conservative rules.
3. Move builtin families from frontend expansion to semantic MIR one at a time,
   with folding, effects, expansion, and runtime tests in the same change.
4. Consolidate external interface/ABI ownership, then replace the historical
   phase labels with the two representation contracts and migrate MIR fixtures.
5. Tune the optimization groups on both forms, including checks and loops newly
   exposed by expansion. Change one pass group at a time.

Keep the existing indexed IR, aggregate representation, local CFG mutation
helpers, and scheduler/EVM IR/assembler split. A generic dialect system,
`Module<Phase>` types throughout all passes, effect-token SSA, full MemorySSA,
a general SSA repair service, and a pass dependency solver are not prerequisites.
Revisit them only when a concrete transform or profile demonstrates the need.

The expected gains are smaller input to expensive early passes, semantic
combines that survive inlining, fewer frontend/backend special cases, and
codegen rejection at the boundary that failed. Runtime gains need measurements:
hiding operations without teaching analyses their effects can make code worse.
Preserve the current bounded call footprints and late aggregate flattening.
Unused return-field elimination can then build on those contracts rather than
return-buffer conventions.

For each migration compare the same successful UI and runtime corpus IDs,
serialized bytecode, hot-call gas, and gas/size-mode sizes. Record instructions,
blocks, generated helpers, and per-pass time before and after expansion; measure
compiler time and peak memory on the same inputs. Retain checks for malformed
ABI inputs, revert payloads, side-effecting arguments, reentrancy, recursive
calls, memory observations, and debug-bytecode neutrality. Structural migrations
should preserve output; optimization changes must explain per-case regressions
and earn their place on runtime gas and output size before compile time.

## CFG edits own phi maintenance

A control-flow edge appears in three places: the source terminator, the target's
stored predecessor list, and each phi's incoming list. Phis use one value per
predecessor block, even when a switch has several cases targeting that block.
Changing only a terminator leaves those other representations stale.

Each transform maintains these structures at its edit sites. There is no
whole-function phi repair pass. A repair scan could remove stale inputs but
could not supply values for newly added edges or fix dominance violations.
The parser's deferred inference of aggregate call and phi types is separate:
it resolves forward references once, without changing control-flow edges.

Use operations with narrow, explicit contracts:

- `replace_terminator` updates only affected successors. It requires phi inputs
  for a new edge before changing the terminator, retains inputs on kept edges,
  and removes them from dropped edges. It preserves debug metadata.
- `fold_terminator_to_jump` keeps an existing successor, removes the other
  successors' phi inputs, and collapses duplicate kept edges without losing
  their value. It preserves the terminator's debug context.
- `invalidate_unreachable_block` clears a block after the caller proves it
  cannot execute. It removes outgoing edges and their phi inputs. Incoming
  backlinks stay until their source terminators change, so dead cycles can be
  processed in either order.
- `split_edge` inserts one block on a logical edge and rekeys the target's phis.
  All duplicate occurrences of that edge go through the same new block.
- A redirect that introduces a predecessor must explicitly supply or construct
  each new phi value. Neither a generic setter nor a repair scan can infer it.

SCCP, check elimination, DCE, CFG simplification, and jump threading use
these operations. Loop preheader creation prepares its phis before redirecting
edges. PRE uses `split_edge`; ABI continuation splitting transfers successor
links and phi inputs with the terminator. Replacing a body with a helper call
also removes the original body's outgoing edges. Frame promotion preserves
control flow, and pure evaluation reconstructs the whole body directly.

The stored CFG and cached analyses are distinct. Updating phis and predecessor
lists does not update dominance, reachability, alias analysis, or loop facts.
The pass machinery invalidates analyses after relevant changes; a pass that
continues querying them after an edit must recompute or update them first.
CSE, DCE, and allocation placement share module call summaries. Changes drop
them unless the pass proves they remain conservative; CSE preserves them when
removing equivalent reads and computations. Preserving function-local CFG or
alias facts alone never preserves call summaries. Consecutive passes in custom
pipelines use the same cache and invalidation rules as the canonical pipeline.
The verifier checks IR at pass boundaries in debug builds and with
`-Zvalidate-ir`. It should report broken invariants rather than repair them.

Terminal-block and function equivalence compare the full instruction with
normalized SSA operands. Literal contents, element widths, enum bounds, and
other semantic fields participate in equality; instruction names alone do not
establish equivalence.

### LLVM comparison

LLVM's predecessor iterator follows basic-block uses in terminator operands,
so it does not need our separate predecessor-vector rebuild. Phi incoming
operands still need maintenance: `BasicBlock::removePredecessor` updates phis,
and utilities such as `SplitEdge` handle particular CFG rewrites. Changing a
successor operand alone is not a complete SSA update. `SSAUpdater` helps when
moving or duplicating definitions requires new merges; it is not an automatic
cleanup after every pass. See LLVM's [CFG iterator](https://llvm.org/doxygen/IR_2CFG_8h_source.html),
[BasicBlock implementation](https://llvm.org/doxygen/IR_2BasicBlock_8cpp_source.html),
[CFG utilities](https://llvm.org/doxygen/BasicBlockUtils_8h_source.html), and
[SSAUpdater](https://llvm.org/doxygen/SSAUpdater_8cpp_source.html).

For this index-based IR, local mutation helpers avoid adding an intrusive
use-list system solely to maintain CFG backlinks. More precise analysis
preservation and a general SSA updater can be added when measurements and
transforms justify their cost.

## Aggregate values are not memory objects

`insert_value` and `extract_value` construct and project fixed SSA structs.
They do not allocate storage, copy bytes, or imply an address. A slice field
carries its pointer and length; a memory-object field carries a `ptr<memory>`, not a
copy of the referenced object.

A raw `i256` field can carry all bits of a pointer. Keep the conversion
explicit: `ptrtoint` exposes pointer bits as an integer; `inttoptr` turns an
integer into a `ptr<memory>` without proving validity or ownership. Neither operation
allocates or copies memory. Field and element loads of a pointer produce a
`ptr<memory>` directly, and later simplification removes redundant word casts. Alias
analysis follows their unchanged addresses.

The verifier checks that semantic accesses receive pointers; the access itself
names the object layout. It also
checks ordinary return counts and void signatures. `ret` returns to a MIR
caller, including for void functions; `stop` ends EVM execution even inside
a helper. ABI lowering converts empty external returns into `stop`. A shared
returnability analysis follows tail-call chains, including cycles, so forwarding a call
cannot hide an incompatible return signature. Proven nonreturning chains stay
exempt. Call-to-tail-call conversion uses the same returnability facts, so it
cannot discard a continuation after a returning tail-call chain. Calls to proven
nonreturning bodies lose their dead continuation even when they produce a result:
`noreturn-calls` cuts it at the start of the semantic pipeline, so the passes after
it see a failing branch through a revert helper leave, and `lower-evm-shaped` cuts
again on the final call graph.
When frame rules prevent a tail jump, the call remains an ordinary `icall` followed
by `invalid`. The function keeps its declared result type: it describes a normal return, not a promise to
return. Slices as well as structs must be gone at the EVM-shaped boundary.

LLVM calls the matching aggregate operations `insertvalue` and `extractvalue`.
Its `insertelement` and `extractelement` operate on vectors, can take dynamic
indices, and have different target-lowering rules. In the SelectionDAG path,
LLVM flattens aggregate values into component DAG values: insertion substitutes
the selected components and extraction selects them. Vector operations instead
use vector-element DAG nodes, which undergo target legalization. See the
[language reference](https://llvm.org/docs/LangRef.html#aggregate-operations) and
[SelectionDAG builder](https://llvm.org/doxygen/SelectionDAGBuilder_8cpp_source.html).

We already have a dedicated `lower-structs` pass. It keeps field order, flattens
nested structs and slice fields, and rewrites aggregate parameters, results,
phis, selects, and calls. It reserves scalar placeholders before rewriting so
loop-carried aggregates do not depend on block traversal order. For example:

```text
s0 = insert_value {word, word}, undef, 0, a
s1 = insert_value {word, word}, s0, 1, b
x = extract_value {word, word}, s1, 0
```

becomes the value substitution `x = a`, with no load or store. An aggregate
`phi [left: {a, b}], [right: {c, d}]` becomes two scalar phis. Stack scheduling
later decides whether their values need stack moves or spills.

The pass runs after ABI and dispatch construction, before frame and memory
lowering. Internal calls remain typed and aggregate-valued until this boundary.
Every function has one `return_type`, with `void` for no result and a struct
for a tuple. ABI lowering records the result components in a separate private
layout, printed as `return_abi=[...]`; before `lower-structs` it preserves the
logical result type. Both ordinary validation and the final phase check verify
that layout against the result type. Changing the result type clears the
selected ABI.

`lower-structs` also deletes the module's struct table. A function that
returns several words then has no result type and prints only its
`return_abi`, which describes the scalar components; the `lowered` phase
rejects the table, struct-typed values, and struct result types.

Here, aggregate results adopt the backend convention: the first scalar result
plus reads of the remaining result words. Those reads occur immediately after the
call so a later call cannot overwrite them. Only this calling convention, real
memory objects, and eventual spills require memory traffic; insertion and
extraction alone do not.

Function compaction compares corresponding instructions, operands and CFG
edges. Calls must target the same function or one of the two bodies being
compared, which permits equivalent self-recursive and mutually recursive
bodies to merge without a call-graph scan. Shared bodies retain both source
origins.

## Output quality and remaining work

Keep aggregates through inlining and high-level optimization, then lower once
at the calling-convention boundary. This keeps return values explicit for
analysis without exposing the shared return buffer too early. Keep physical
stack moves in the MIR-to-EVM scheduler and byte offsets in the assembler.
Adding another insert/extract lowering pass would duplicate `lower-structs`.

Instruction simplification forwards projections through insertion chains before
lowering. Its bounded walk handles overwritten fields and nested aggregates
without hanging on malformed unreachable cycles. It preserves nominal type
changes for the explicit conversion at the lowering boundary. Both struct and
memory-object lowering prune unreachable definitions before resolving value
substitutions.

Further output optimizations can remove unused fields and return components
where all callers allow it, or simplify scalar phis exposed by lowering. Those
are separate transforms with their own profitability constraints.
Early flattening can expose scalar optimizations but also enlarge IR and extend
live ranges; materializing aggregates in memory adds aliasing and memory costs.
Neither should be chosen without checking generated code.

Compare runtime gas first, then gas- and size-mode bytecode, with compile time
as a tie-breaker. Check the same successful corpus cases and serialized bytecode,
not only total size. CFG maintenance changes must retain behavior; fewer repair
scans alone are not evidence of better generated code. Debug metadata must stay
bytecode-neutral throughout these rewrites.

Static allocation keeps shared frames fixed so one entry's local objects cannot
raise another entry's heap floor. Locals go before spills when their PUSH widths
stay unchanged, after spills when they fit below shared frames, or after the
entry's reachable frames. Entries with backward heap consumers keep dynamic
allocation: a guard belongs below the initial heap, while later allocations
must remain adjacent to their resulting free-memory pointer. Prefix analysis
covers physical memory reads and writes, including logs, both call buffers,
and return/revert data. It follows bounded constant add/sub offsets with EVM
modular arithmetic, including helper returns and merged paths. Constant masks
that clear low bits retain the base's prefix and reserve the largest extra
backward displacement the mask can introduce. Matching division/multiplication
and right/left shifts retain the same alignment bound. Scalar helper parameters acquire
heap provenance from actual call arguments; helper results retain the offsets
of their returned values. Unknown scalar arithmetic cannot create a heap origin.
Forward offsets reduce the required prefix, but never below zero. This analysis
covers constant working prefixes, not arbitrary unbounded assembly pointer arithmetic.
A prefix that cannot fit in the address space produces a codegen diagnostic. Allocation
coalescing uses the same address-range proof as alias analysis when crossing
memory accesses; a pointer type alone cannot establish that they avoid the FMP.
An allocation marked `preserves_fmp` must keep
its FMP address and bump, even when folding makes its size constant. Coalescing
only combines infallible allocations and stops at control effects; allocation
panic checks remain at their original program points. Standard and packed ABI bytes
results retain their allocation point because source code can observe the FMP bump.
Dynamic encoding also uses this requirement when it writes the output before
reserving its final size. The flag round-trips through MIR text.

Load PRE inserts reads only when the join prefix cannot revert, terminate, or
diverge. Availability on one predecessor does not make it safe to execute a load
before the check guarding its original path. A value already available on every
incoming path can still replace a redundant load without inserting an access.

CSE and load PRE avoid extending a load from an allocation base or a constant
address across blocks solely to eliminate a cheap reload; a stored word is
still forwarded. They can reuse a value already live across
the edge, and load PRE prefers an equivalent constant or already-live value.
The EVM revert pass removes an existing branch inversion around a cold payload
when success can fall through after layout; it preserves the payload's target.
After code sharing, the EVM peephole keeps a stored word on the stack for an
immediate reload of the same storage or transient slot. This avoids extending
MIR live ranges or changing earlier outlining choices.

Private branch successors can retain their live stack before the backend imposes
an argument-only layout. A condition that remains live keeps the global plan,
which avoids disturbing loop-entry layouts. Cold terminal siblings may keep
unused stack words, but their payloads and required live-ins stay explicit.

Final CFG cleanup exposes acyclic branch triangles as structural conditional
terminators. Layout places the taken arm before its join so assembly can omit
the arm’s jump. Known loops and cold arms keep their existing order, and the
conversion preserves source origins and keeps glued instructions intact. Debug events move to retained operations where representable.

EVM layout packs small shared terminal traces, and cold traces that end in a jump such
as revert stubs, below the PUSH1 address limit.
It moves the whole fallthrough trace, so moving a shared exit does not insert
jumps between its predecessor blocks. Multi-block traces must end at an exit
with at least four references beyond the low-address range; the stricter limit
avoids moving hot code for weak size gains. Packing reserves space for one-byte
indexed jump tables, since wider entries use a larger stride table, or shifts and masking
with `-Zpack-wide-jump-tables`.

Packed ABI encoding skips allocation rounding when every component occupies
whole words, while retaining overflow checks. Storage-byte pushes place the
short-header path first so packed writes can fall through during growth.

A byte string operand of an ABI encoding names its location in packed parts and
layouts (`memory_bytes`, `calldata_bytes`, `storage_bytes`), and the encoder
reads it in place when it runs, after the operands that follow it. A storage
operand travels as its slot and its words go from storage into the output with
no memory copy of the value.

Semantic checks fold a negated condition into their failure polarity. This lets
ordinary dead-code cleanup remove the predicate before conversion and exposes
phi-only short-circuit joins to jump threading. Builtin expansion also runs
memory DSE with unread-allocation removal for buffers whose writes become
visible at that boundary; their allocation and failure behavior remain intact.

Revert outlining runs once per optimization mode. Gas mode shares source and
builtin payloads before arithmetic expansion, preserving local overflow edges
for stack scheduling. Size mode includes arithmetic payloads in the shared
helpers to avoid duplicated stack and exit code.

Stack scheduling emits each private predecessor chain before its continuation,
including blocks appended during conversion, then the other blocks in a reverse
postorder that enters a loop's own blocks last. The EVM IR layout passes choose
the final order.

Stack layout planning covers ordinary joins as well as phi edges. Removing a
function's last phi must not disable carrying live values through its other
branches. Typed catch clauses test their selector and payload only when reached,
so an earlier matching clause does not compute later catch conditions.

A bare catch needs no copied return-data object. It leaves the EVM return-data
buffer available to inline assembly. Stack planning pushes constants at their
uses, so a constant used on only one branch never rides its sibling edge.

Final EVM peepholes move a word store immediately followed by a return of that
word to scratch memory only when a preceding word store in the same block proves
that the original range is already expanded. The proof stops at inline jump
destinations. This keeps memory-limit halts and reduces pushes after tail sharing
has settled. Reads do not establish this proof because later dead-code cleanup
may remove them. A different return range or an intervening instruction keeps
the original address.

Final store cleanup consumes a stack word directly when a duplicate is stored
and its original is discarded immediately afterward. It preserves the order of
the remaining stack and does not cross a glued boundary. Debug events move to
the retained store.

Gas cleanup can copy an eight-byte word-return body into a stub shared by
multiple empty stubs. This removes an extra jump while retaining distinct
return labels. Size mode keeps the shared body. Debug events from the copied
body and replaced jump move to retained operations where representable.

When both branch arms terminate normally, gas layout places the false arm first.
The true arm then uses the existing condition directly, avoiding an inversion
and exposing its return path to later sharing and placement.

Tail merging reuses an existing whole-body terminal suffix when there are no
nested shared tails. Other return labels remain distinct jump stubs, so sharing
avoids an extra block without changing address identity or nested fallthrough
paths. Ambiguous function-entry events are dropped after selecting the rewrite.

The lowered pipeline folds constant results before branch cleanup and stack scheduling. It keeps other value identities and instruction choices intact to avoid lengthening live ranges after representation lowering.

MIR blocks and functions carry a hotness attribute, written `bb3 [cold]:` for a block and `cold`
in a function's attribute list. A function is cold when every exit it can reach aborts, and a
block is cold when it aborts or only leads to cold blocks; the gas objective also marks blocks with
no path to a normal exit. The pass manager recomputes the attributes before the first pass, so a
parsed `cold` is overwritten, and after every pass that changes the module, so passes and the
backend read current values. The gas objective prices cold code like a size build, because it
does not run on a successful call and its bytes are deposited anyway.

A function the `@custom:solar-cold` tag marks carries the attribute `cold_hint`, which parsing
keeps. It says the function is rarely run and nothing about whether it returns, so it never makes a
call an abort and leaves `cold` alone. Every block of the function is cold, and so is the code
behind a call to it that only a cold edge enters, such as a branch into the call. A call on the only
path leaves its caller hot. The function and the inliner's decision to clone it are priced like
cold code.

A block carries `cold_hint` too, written `bb3 [cold, cold_hint]:` next to its `cold` hotness: the
source says the block runs rarely, as for a function. Lowering sets it on every block it creates
for a `catch` clause of a `try`, typed and bare, as LLVM treats the unwind edge of an `invoke` and
rustc a cleanup path. The analysis only reads it. The block is cold under every objective, and it
seeds the same region walk as a call to a `cold_hint` function, so the code only it reaches is cold
too, while the success path and the join stay hot. Passes keep the hint with the code: a cloned
block, as inlining and loop versioning make, copies it, both halves of a split block have it, a
block merged into its sole predecessor takes the predecessor's, and a block that replaces equal
blocks keeps it only if every one had it.

A block header may end in `!metadata(span=10..20)`, written `bb3 [cold] !metadata(span=10..20):`.
It is the origin of the block's label, the source location of the `JUMPDEST` that marks the block,
as solc gives a tag the location active where the tag is placed. Lowering sets it when it places a
block: the function definition for the entry block, the declaration of a fallback or receive function
for its route, and the enclosing statement for the else block of an `if` and the header and exit of a
loop. The end block of a source `if` has none, like the jumps out of its arms. Text prints it under the same rule as an
instruction's span, so lowered MIR dumps do not show it. A pass that keeps a block keeps its label,
one that merges the block into its predecessor drops it, and one that bypasses an empty block
(`jump-threading`, `cfg-simplify`) or replaces a duplicate function body merges that block's label
into its target, as it does for instruction spans. A block a pass creates, such as a
preheader, an edge block or the second half of a split, starts without a label. A cloned block, as
inlining and the loop passes make, keeps the label of the block it copies, as LLVM's
`CloneBasicBlock` keeps the debug locations of the code it clones.

The scheduler carries known loop membership into EVM IR, and block merging
preserves it. Gas-mode outlining keeps loop computations and large pushes
inline, except in cold blocks, whose sites it prices by bytes alone. Tail
merging can reuse an existing non-loop tail from a loop, but loop blocks do not
seed new sharing groups. Index non-loop paths first so their position in the
block list does not prevent reuse.

### Backend layout in final dumps

`-Zdump=mir-final` runs backend placement and appends versioned
`; backend-memory-v1` comments to the lowered module. `solar-mir` parses and
prints them (`crates/mir/src/backend_memory.rs`; the parser also reads the same
records after `//`), and the backend fills them in
`backend/evm/codegen/`. The records give static allocation addresses, dynamic
FMP increments, published return-buffer addresses, entry FMP initialization,
heap-floor constants, the end of the frames and spill slots each runtime entry
reaches, and return projections kept on the stack. They describe the runtime
artifact; constructor execution is not modeled. Allocation and instruction
ordinals follow printed block order (RPO followed by unreachable blocks), so the
parser can recover them even when it renumbers SSA values. Duplicate or
malformed records are rejected. Stack-return records must independently match
the MIR buffer offsets and cannot hide an escaping pointer or cross a memory
effect.

These records are execution metadata and never affect optimization or emitted
bytecode. `-O none -Zdump=mir,mir-final` retains both the built and final
modules. The MIR interpreter (`crates/mir-interpreter`) declines
layout-dependent operations in handwritten MIR that omits their placements, and
`msize` until memory reaches the recorded frame end. It does not infer
independence by trying two synthetic addresses: both can give the same wrong
result for a pointer comparison.
