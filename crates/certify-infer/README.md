# solar-certify-infer

Untrusted inference of the certificates solar's certification hands to Lean. It reads the stage
documents `solar -Zemit-lean-stages` writes (`stages.json` and the final `Evm<N>.json`, the
[`solar-certify-schema`](../certify-schema) types) and computes data the kernel re-checks. A
wrong inference only fails a proof; nothing here is a reason to pass.

| Module | What it infers | Lean checker | Replaces |
| --- | --- | --- | --- |
| `asm` | `Assemble.Cert` and the highest entry heights: `infer` (`checkL`, or `checkC` with dynamic memory), `infer_known` (`checkK`, with the constants each block is entered with), `infer_route` (which of the two), `outside` (the first instruction outside the fragment) | `AssembleLoop`, `AssembleCut`, `AssembleRec.checkR` (with heads) | `tools/certify/asm_cert.py` |
| `frames` | `infer_frames`: the certificate and `AssembleRec.Frames` of a program with one recursive function | `AssembleRec.checkF` | `asm_cert.py`'s `infer_frames` |
| `ctx` | `infer_ctx`: `AssembleCtx.CtxCert`; `ctx_gas`: the checked blocks' memory bound, flags and costs for a skip set, a slice or a selector | `AssembleCtx.checkX`, `AssembleCtxGas.checkXL` | `asm_ctxl.py`, the inference of `gen_ctxgas.py` |
| `fuel` | the one loop's header, `B`, `E`, `X` and `F = E + M * B + X`; `loop_fuel`: the `LoopFuel` document (every number an exact integer, with `Kmax`; or why the loop is unsupported) and `verdict_line` | `Verify.Gas.FixedFuel.verdictOf` | `fixed_fuel.py`'s control-flow part, `loop_resources.py`'s numbers |
| `limit` | `restricted_fuel`: the fuel's parts over the control flow one selector's calls reach; `loop_limit`: the loop's shape (down, up, rotated or dec) and the limit that bounds its measure on every entry path (a calldata argument, an initial storage slot or literals); `call_loop_fuel`: the `LoopFuel` document of one function's loop with that bound | the kernel's re-check of every path of the generated resource module | `loop_resources.py`'s `restricted_fuel`, `limit_of`, `entry_bound` and the shape search of `generate` |
| `sym` | symbolic words and the paths through one block (`evaluate`, `outcomes`) the two above read the program with | | `loop_resources.py`'s symbolic words and `run_path` |
| `stage_fuel` | the block fuel the published statement's gas bound is taken at: `loop_bound`, the most loop-header visits of one run of the first lowered MIR, and `block_fuel`, the final EVM IR's blocks times the square of one more than its call sites times one more than those iterations | the final EVM IR's run ends within it (the Shape's gas bound) | `certify.py`'s `loop_bound` and `fuel` (the fixed fuel `generic.gas_need` takes the bound at) |
| `gas` | `gasBoundL = 22100 * fuel * max(costs) + 3w + w^2/512`, `w = top / 32` | `AssembleLoop.gasBoundL` | `gen_ctxgas.gas_bound` |
| `leaves` | the input of `invariant`: the leaves of a loop's cut-point check (`LoopLeaves`, the proposed `loop_leaves` document), read from the schema-style JSON or the positional `loop leaves 1` files Lean's `GenInfer.exportLeaves` and `GenWhile.probe` write | | `loop_infer.py`'s reader |
| `invariant` | a loop's invariant and measure: Spacer on the Horn clauses (z3 from `SOLAR_VERIFY_Z3` or `PATH`, SMT-LIB over stdin), then interval bounds with Houdini, the measure search and z3's screening of every sequent of `allSeqsW` (`infer`, with the old report); `mir_candidate` and `while_candidate` give the `loop_candidate` document, the while route's source invariant from its `@custom:invariant` annotations when they check (`annotation`) | `Verify.Phase3.Infer.allSeqsW`, `GenInfer.emit`, `GenWhile.emit` | `tools/certify/loop_infer.py`, `loop_cuts.py`'s `annotated_candidate` and `loop_annotations` |

`Contract::read(dir)` reads one contract's export directory and writes its `asm_cert` documents,
each with its route set explicitly: `asm_cert` (`loop` or `known`, with `knowns`),
`asm_cert_contexts` (`contexts`, with `ctxs` and memory unbounded), `asm_cert_contexts_gas`
(`contexts`, with `ctxs`, `skipped`, the checked blocks' `top` and, given the block fuel,
`gas_bound`) and `asm_cert_recursive` (`recursive`, with `frames`). `asm_cert_at` is `asm_cert`
with the gas bound at a block fuel, such as `statement_fuel` (`stage_fuel` on the export's first
lowered MIR), the one the Python driver's statement states.

The Lean text of the resource module (its block facts and proof trees) is still written by
`loop_resources.py`; `limit` checks the same paths that module states but writes no proof.

The source-level part of the fixed-fuel stage (the counted loop's shape from the solc AST, which
gives `M` and where the limit is read) is the caller's: `loop_fuel` takes it as a `LoopBound`.

## Tests

```sh
cargo nextest run -p solar-certify-infer
```

`tests/fixtures/<name>/` holds the stage export of one contract (the certification examples and
a sample of the codegen UI tests) with `expected.json` and `expected_ctx.json`: the
certificates the Python inference gave for the same export's Lean stage text when this crate
replaced it. The differential tests check every fixture against them; bless an intended change
with `SNAPSHOTS=overwrite` and review the diff. `expected_limit.json` holds, for calls of each
selector the fixture's dispatch compares with and zero to two word arguments, the restricted fuel
and the loop's shape and limit the Python gave (or its refusal); `tests/it/limit.rs` checks them.

`tests/statement_fuel/<name>/` holds the `stages.json`, first lowered MIR and final EVM IR of one
contract with `expected.json`: the route, iterations, block fuel and gas bound the Python driver
gave on the same export's Lean text; `tests/it/statement_fuel.rs` checks them.

`tests/underflow/<name>/` holds the source, `stages.json`, first lowered MIR and final EVM IR of
one contract whose entry heights fall below zero, where `asm_cert.py` gave the same heights and
the inference refuses (`InferError::Underflow`); `tests/it/underflow.rs` checks the refusal.

`tests/loop_infer/cases/<name>/` holds one input of the loop invariant inference (`leaves.json`, `case.json` with the target and engines, and `candidate.json` for a screened candidate) with `expected_report.json` and `expected_candidate.json`: what `loop_infer.py` gave on it, integers past 2^53 as strings. They are `test_loop_infer.py`'s inputs and a while route source system; `tests/it/loop_infer.rs` checks them (skipped without z3) and ports `test_loop_infer.py`'s cases. The Lean generator modules `loop_infer.py` writes (`--gen`, `--lean-neg`) are not ported: `Outcome::candidate_json` gives the `I_lean` and `mu_lean` terms the Lean drivers read during the transition.
