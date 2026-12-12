import SolarTV.Correspondence
import SolarTV.EVMIR.Gas
import SolarTV.EVMIR.GasSafety
import SolarTV.EVMIR.Memory
import SolarTV.EVMIR.Ops
import SolarTV.EVMIR.Precompiles.BLS12381
import SolarTV.EVMIR.Precompiles.BN254
import SolarTV.EVMIR.Precompiles.Blake2F
import SolarTV.EVMIR.Precompiles.Bytes
import SolarTV.EVMIR.Precompiles.Curve
import SolarTV.EVMIR.Precompiles.CurveChunks
import SolarTV.EVMIR.Precompiles.Execute
import SolarTV.EVMIR.Precompiles.Field
import SolarTV.EVMIR.Precompiles.Gas
import SolarTV.EVMIR.Precompiles.KZG
import SolarTV.EVMIR.Precompiles.MapConstants
import SolarTV.EVMIR.Precompiles.Maps
import SolarTV.EVMIR.Precompiles.Observe
import SolarTV.EVMIR.Precompiles.Pairing
import SolarTV.EVMIR.Precompiles.RIPEMD160
import SolarTV.EVMIR.Precompiles.SHA256
import SolarTV.EVMIR.Precompiles.Safety
import SolarTV.EVMIR.ContinuationFlow
import SolarTV.EVMIR.ControlFlow
import SolarTV.EVMIR.InteractionTrace
import SolarTV.EVMIR.ProofTable
import SolarTV.EVMIR.Precompiles.Signatures
import SolarTV.EVMIR.StackGraph
import SolarTV.EVMIR.SourceGraph
import SolarTV.EVMIR.StackReachability
import SolarTV.EVMIR.StackSafety
import SolarTV.EVMIR.State.Create
import SolarTV.EVMIR.State.Decode
import SolarTV.EVMIR.State.Delegation
import SolarTV.EVMIR.State.Environment
import SolarTV.EVMIR.State.Interpreter
import SolarTV.EVMIR.State.Messages
import SolarTV.EVMIR.State.Normalize
import SolarTV.EVMIR.State.Observe
import SolarTV.EVMIR.State.Safety
import SolarTV.EVMIR.State.Selfdestruct
import SolarTV.EVMIR.State.StorageAccess
import SolarTV.EVMIR.State.Types
import SolarTV.EVMIR.Transforms.IndexedJump
import SolarTV.EVMIR.Transforms.EqIszeroJumpi
import SolarTV.EVMIR.Transforms.BranchLayout
import SolarTV.EVMIR.Transforms.GasSwapAdd
import SolarTV.EVMIR.Transforms.StackPeephole
import SolarTV.EVMIR.Transforms.SwapPairs
import SolarTV.Keccak
import SolarTV.KeccakSafety
import SolarTV.MIR.Effects
import SolarTV.MIR.Import
import SolarTV.MIR.Ops
import SolarTV.MIR.State.Abi
import SolarTV.MIR.State.AbiDecode
import SolarTV.MIR.State.AbiEncode
import SolarTV.MIR.State.AbiRequire
import SolarTV.MIR.State.Aggregates
import SolarTV.MIR.State.Allocation
import SolarTV.MIR.State.Frames
import SolarTV.MIR.State.GasTrace
import SolarTV.MIR.State.IR
import SolarTV.MIR.State.Interpreter
import SolarTV.MIR.State.Layout
import SolarTV.MIR.State.Links
import SolarTV.MIR.State.LoopStep
import SolarTV.MIR.State.Messages
import SolarTV.MIR.State.Normalize
import SolarTV.MIR.State.Observe
import SolarTV.MIR.State.Ops
import SolarTV.MIR.State.Packed
import SolarTV.MIR.State.PackedArrays
import SolarTV.MIR.State.PackedRefs
import SolarTV.MIR.State.Prefix
import SolarTV.MIR.State.Returns
import SolarTV.MIR.State.Safety
import SolarTV.MIR.State.ScalarNormalize
import SolarTV.MIR.State.Slots
import SolarTV.MIR.State.StorageArrays
import SolarTV.MIR.State.StorageBytes
import SolarTV.MIR.State.StorageTrace
import SolarTV.MIR.State.StoreTrace
import SolarTV.MIR.State.Values
import SolarTV.MIR.Transforms.AffineLoop
import SolarTV.MIR.Transforms.CallOperands
import SolarTV.MIR.Transforms.CarrierCopies
import SolarTV.MIR.Transforms.Casts
import SolarTV.MIR.Transforms.CfgFlow
import SolarTV.MIR.Transforms.CheckElim
import SolarTV.MIR.Transforms.CoalesceAlloc
import SolarTV.MIR.Transforms.ContinuedCounter
import SolarTV.MIR.Transforms.DCE
import SolarTV.MIR.Transforms.DceEffects
import SolarTV.MIR.Transforms.DeadArguments
import SolarTV.MIR.Transforms.DeadSSA
import SolarTV.MIR.Transforms.DeadSlice
import SolarTV.MIR.Transforms.DeadStore
import SolarTV.MIR.Transforms.FreshHeap
import SolarTV.MIR.Transforms.FunctionDCE
import SolarTV.MIR.Transforms.GuardedWidths
import SolarTV.MIR.Transforms.HeapCursor
import SolarTV.MIR.Transforms.LoopSimulation
import SolarTV.MIR.Transforms.LowerAddressCall
import SolarTV.MIR.Transforms.LowerAlloc
import SolarTV.MIR.Transforms.LowerIntegers
import SolarTV.MIR.Transforms.LowerReturndata
import SolarTV.MIR.Transforms.LowerSlices
import SolarTV.MIR.Transforms.MergeAborts
import SolarTV.MIR.Transforms.PhaseShaping
import SolarTV.MIR.Transforms.PhiEdges
import SolarTV.MIR.Transforms.PhiThread
import SolarTV.MIR.Transforms.PrivateCursor
import SolarTV.MIR.Transforms.ProductInit
import SolarTV.MIR.Transforms.RecursiveCalls
import SolarTV.MIR.Transforms.RenamePhiPredecessors
import SolarTV.MIR.Transforms.RoundedExtent
import SolarTV.MIR.Transforms.ScalarChecks
import SolarTV.MIR.Transforms.ScalarReuse
import SolarTV.MIR.Transforms.Schedule
import SolarTV.MIR.Transforms.StateReadReuse
import SolarTV.MIR.Transforms.TrimSwitchDefaults
import SolarTV.MIR.Transforms.TypeDCE
import SolarTV.MIR.Transforms.WidthTestFacts
import SolarTV.MIR.Transforms.WordRewrite
import SolarTV.MIR.Universal
import SolarTV.Memory
import SolarTV.MemorySafety
import SolarTV.Outcome
import SolarTV.State.ByteMemory
import SolarTV.State.Calls
import SolarTV.State.CheckedHashes
import SolarTV.State.Context
import SolarTV.State.Fork
import SolarTV.State.Journal
import SolarTV.State.MemoryLaws
import SolarTV.State.MemoryNormalize
import SolarTV.State.Storage
import SolarTV.State.StorageSafety
import SolarTV.State.Trace
import SolarTV.State.World
import SolarTV.Word
import SolarTV.WordSafety

-- Keep the transitive axiom sets visible on the pinned toolchain. An admitted
-- proof introduces sorryAx and fails the build even if it lives in an import.
/-- info: 'SolarTV.MIR.simplify_switch' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.simplify_switch

/-- info: 'SolarTV.EVM.eq_iszero_jumpi' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.eq_iszero_jumpi

/-- info: 'SolarTV.MIR.erase_unused' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.erase_unused

/-- info: 'SolarTV.MIR.rename_phi_predecessors' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.rename_phi_predecessors

/-- info: 'SolarTV.MIR.truncate_extended_address' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.truncate_extended_address

/-- info: 'SolarTV.MIR.increment_below_bound' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.increment_below_bound

/-- info: 'SolarTV.MIR.cannot_drop_overflow' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.cannot_drop_overflow

/-- info: 'SolarTV.EVM.swap_add' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.swap_add

/-- info: 'SolarTV.EVM.dropping_full_push_pop_changes_outcome' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.dropping_full_push_pop_changes_outcome

/-- info: 'SolarTV.MIR.dead_store' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.dead_store

/-- info: 'SolarTV.EVM.Gas.swap_add_refines' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Gas.swap_add_refines

/-- info: 'SolarTV.Word.power_eq_pow' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Word.power_eq_pow

/-- info: 'SolarTV.Keccak.empty' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Keccak.empty

/-- info: 'SolarTV.Storage.overwrite' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Storage.overwrite

/-- info: 'SolarTV.Storage.sentry_rejects' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Storage.sentry_rejects

/-- info: 'SolarTV.Calls.reverted_restores_journal' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.Calls.reverted_restores_journal

/-- info: 'SolarTV.MIR.State.simultaneous_phis' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.simultaneous_phis

/-- info: 'SolarTV.MIR.State.work_limit_is_not_equivalence' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.work_limit_is_not_equivalence

/-- info: 'SolarTV.Execution.slotsWrite_overwrite' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Execution.slotsWrite_overwrite

/-- info: 'SolarTV.Execution.flatten_wordBytes' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Execution.flatten_wordBytes

/-- info: 'SolarTV.Execution.readWord_writeWord' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Execution.readWord_writeWord

/-- info: 'SolarTV.MIR.State.run_next' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.run_next

/-- info: 'SolarTV.MIR.State.live_return_data_is_observable' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.live_return_data_is_observable

/-- info: 'SolarTV.MIR.State.project_inserted_field' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.project_inserted_field

/-- info: 'SolarTV.MIR.State.uninitialized_neighbor' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.uninitialized_neighbor
