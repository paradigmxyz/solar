# Close the MIR Lean coverage gaps

Track the nine partially admitted MIR instructions in
[the operation inventory](solar-tv/OPERATIONS.md#partially-admitted-mir-families).

- [x] Bind `GAS` samples to reached MIR sites and replay loops and internal calls.
- [x] Derive `create` and `create2` budgets from checked Cancun bytecode traces.
- [x] Admit full-width gas requests for `extcall`, `call`, `callcode`,
  `staticcall`, and `delegatecall` when the caller budget is known.
- [x] Derive `GAS` and `CALL` budgets from an emitted path with symbolic calldata
  and starting gas. Check success, revert, unaffordable memory growth, and
  reentry for the adjacent zero-value, empty-input Cancun call.
- [x] Connect emitted `icall` arguments and returns to stack and spill slots
  for the checked Cancun fixtures. Check dispatch targets, recursive save and
  restore, and two-word return-buffer publication.
- [x] Extend emitted call and creation proofs to Amsterdam's execution gas,
  reservoir, and nested-frame settlement for the checked runtime entries.
- [x] Check non-adjacent GAS and CALL in the emitted Cancun caller with
  symbolic calldata, value and starting gas. Bind the payload to captured MIR
  and check that reached MIR reentry commits or rolls back with the caller.
- [x] Verify each family in Lean and independent Rust replay, then update the
  inventory with the exact supported scope.
- [x] Derive argument, spill-lifetime, and return placement checks from reached
  bytecode paths for arbitrary operand and result arities. The checker takes
  the reached path and the MIR correspondence at its entry cut as inputs.
- [x] Discover transfers and return cuts from a closed graph of the emitted
  runtime, including both branch arms and backedges with repeated facts.
- [x] Check dynamic word-store, byte-store, and copy footprints against active
  spill slots under the stated symbolic input bounds. Check the alias controls
  in Lean and pinned Rust replay.
- [x] Derive Amsterdam caller budgets for an ordered sequence of GAS, calls,
  creations and state effects along reached bytecode paths. Check the direct
  MIR sites and child settlement, including repeated sites and backend-only
  exhaustion.
- [ ] Automatically establish the caller correspondence for all symbolic inputs
  and starting meters of a new capture. The reached-path checker has a general
  soundness theorem and still checks admission per input and meter.
- [x] Compose checked MIR and bytecode cuts through nested internal calls using
  a decreasing activation measure. Check the changing caller frames and exact
  gas threshold of an emitted recursive entry in Lean and Rust replay.
- [ ] Infer the activation measure and cut correspondence for new recursive
  captures. The composition theorem takes these obligations as inputs.
