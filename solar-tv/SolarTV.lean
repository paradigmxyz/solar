import SolarTV.MIR.Transforms.DCE
import SolarTV.MIR.Transforms.DeadSSA
import SolarTV.MIR.Transforms.Schedule
import SolarTV.MIR.Transforms.MergeAborts
import SolarTV.MIR.Transforms.DeadSlice
import SolarTV.MIR.Transforms.FunctionDCE
import SolarTV.MIR.Transforms.CoalesceAlloc
import SolarTV.Correspondence
import SolarTV.MIR.Import
import SolarTV.MIR.Universal
import SolarTV.MIR.Transforms.Casts
import SolarTV.MIR.Transforms.CheckElim
import SolarTV.MIR.Transforms.AbiValidation
import SolarTV.MIR.Transforms.TrimSwitchDefaults
import SolarTV.MIR.Transforms.RenamePhiPredecessors
import SolarTV.MIR.Transforms.PhiEdges
import SolarTV.MIR.Transforms.LowerAlloc
import SolarTV.MIR.Transforms.LowerAllocPrefix
import SolarTV.EVMIR.Transforms.EqIszeroJumpi
import SolarTV.EVMIR.Transforms.BranchLayout
import SolarTV.EVMIR.Transforms.StackPeephole
import SolarTV.EVMIR.Transforms.ContextualPeephole
import SolarTV.EVMIR.Transforms.LateWord
import SolarTV.EVMIR.Transforms.RelocatedReturn
import SolarTV.EVMIR.Transforms.EncodedTable
import SolarTV.EVMIR.Transforms.IndexedGuard
import SolarTV.EVMIR.Transforms.IndexedEntry
import SolarTV.EVMIR.Transforms.ContinuationLayout
import SolarTV.EVMIR.Transforms.InternalCallLayout
import SolarTV.EVMIR.Transforms.CallPlacement
import SolarTV.EVMIR.Transforms.CallDiscovery
import SolarTV.EVMIR.Transforms.SymbolicPlacement
import SolarTV.EVMIR.State.StackFrame
import SolarTV.EVMIR.State.BackendEntry
import SolarTV.EVMIR.State.ArtifactLayout
import SolarTV.EVMIR.State.Relocations
import SolarTV.EVMIR.State.SymbolicEntry
import SolarTV.EVMIR.Transforms.StopTail
import SolarTV.EVMIR.Transforms.ERC20Layout
import SolarTV.EVMIR.StackSafety
import SolarTV.EVMIR.Memory
import SolarTV.EVMIR.MemoryProjection
import SolarTV.EVMIR.MemoryWrites
import SolarTV.MIR.Transforms.DeadStore
import SolarTV.MemorySafety
import SolarTV.EVMIR.GasSafety
import SolarTV.EVMIR.Transforms.GasSwapAdd

import SolarTV.State.StorageSafety
import SolarTV.State.Calls
import SolarTV.KeccakSafety
import SolarTV.WordSafety

import SolarTV.EVMIR.State.Normalize
import SolarTV.EVMIR.Region
import SolarTV.EVMIR.Prefix
import SolarTV.EVMIR.MemoryPrefix
import SolarTV.EVMIR.StackReachability
import SolarTV.EVMIR.CodeRelocations
import SolarTV.EVMIR.Suffix
import SolarTV.EVMIR.Transforms.StackSchedule
import SolarTV.EVMIR.Transforms.RepeatedStore
import SolarTV.EVMIR.Transforms.TailMerge
import SolarTV.EVMIR.ContextSafety
import SolarTV.EVMIR.State.Observe
import SolarTV.EVMIR.State.Safety
import SolarTV.EVMIR.Precompiles.CurveChunks
import SolarTV.EVMIR.Precompiles.Observe
import SolarTV.EVMIR.Precompiles.Safety
import SolarTV.MIR.State.Observe
import SolarTV.MIR.State.Safety
import SolarTV.MIR.State.Normalize
import SolarTV.MIR.State.Prefix
import SolarTV.MIR.State.GasTrace
import SolarTV.EVMIR.Transforms.SymbolicCaller
import SolarTV.EVMIR.Transforms.SampledPayload
import SolarTV.MIR.Effects
import SolarTV.EVMIR.Effects
import SolarTV.EVMIR.SourceGraph
import SolarTV.EVMIR.StackGraph
import SolarTV.EVMIR.ControlFlow
import SolarTV.EVMIR.ContinuationFlow
import SolarTV.EVMIR.InteractionTrace
import SolarTV.EVMIR.State.CallRefinement
import SolarTV.EVMIR.State.FundedTrace
import SolarTV.EVMIR.Transforms.SampledCall
import SolarTV.EVMIR.Transforms.FundedCallWindow
import SolarTV.EVMIR.Transforms.CallBudgetProfile
import SolarTV.EVMIR.Transforms.GasObserver
import SolarTV.MIR.Transforms.PricedEntry
import SolarTV.MIR.Transforms.AmsterdamEntry
import SolarTV.MIR.Transforms.AmsterdamCaller
import SolarTV.MIR.Transforms.CallerCut
import SolarTV.EVMIR.State.Transactions.MeteredPrefix
import SolarTV.EVMIR.State.Transactions.TerminalPrefix
import SolarTV.EVMIR.Transforms.SampledRequest
import SolarTV.EVMIR.Transforms.MeteredSample
import SolarTV.EVMIR.Transforms.FlashRepayment
import SolarTV.EVMIR.Transforms.FlashCallbackPair
import SolarTV.EVMIR.Transforms.FlashRoutePair
import SolarTV.EVMIR.Transforms.FlashEntry
import SolarTV.EVMIR.Transforms.PermitRecovery
import SolarTV.EVMIR.Transforms.PermitRefinement
import SolarTV.EVMIR.Transforms.AbiRefinement
import SolarTV.EVMIR.Transforms.HeapEntry
import SolarTV.EVMIR.Transforms.ReturnBuffer
import SolarTV.EVMIR.Transforms.CompactPushes
import SolarTV.EVMIR.Transforms.SwapPairs
import SolarTV.MIR.Transforms.CfgFlow
import SolarTV.MIR.Transforms.PhiThread
import SolarTV.MIR.Transforms.CallOperands
import SolarTV.MIR.Transforms.RecursiveCalls
import SolarTV.MIR.Transforms.InternalCallComposition
import SolarTV.MIR.Transforms.DeadArguments
import SolarTV.MIR.Transforms.ScalarChecks
import SolarTV.MIR.Transforms.GuardedWidths
import SolarTV.MIR.Transforms.WidthTestFacts
import SolarTV.MIR.Transforms.ScalarReuse
import SolarTV.MIR.Transforms.DceEffects
import SolarTV.MIR.Transforms.StateReadReuse
import SolarTV.MIR.Transforms.HeapCursor
import SolarTV.MIR.Transforms.PrivateCursor
import SolarTV.MIR.Transforms.ProductInit
import SolarTV.EVMIR.State.Transactions.SetCode
import SolarTV.EVMIR.State.Transactions.Reservoir
import SolarTV.EVMIR.State.Transactions.NestedReservoir
import SolarTV.EVMIR.State.Transactions.Storage
import SolarTV.EVMIR.State.Transactions.Stateful
import SolarTV.EVMIR.State.Transactions.Validation
import SolarTV.EVMIR.State.Transactions.AmsterdamMessage
import SolarTV.EVMIR.State.Transactions.BlockGas
import SolarTV.EVMIR.State.Transactions.AmsterdamBlock
import SolarTV.EVMIR.State.Transactions.AmsterdamHeader
import SolarTV.MIR.Transforms.FreshHeap
import SolarTV.MIR.Transforms.TypeDCE
import SolarTV.MIR.Transforms.LowerDispatch
import SolarTV.MIR.Transforms.RoutedDispatch
import SolarTV.MIR.Transforms.DispatchGuardHoist
import SolarTV.MIR.Transforms.LibraryDispatch
import SolarTV.MIR.Transforms.DispatchDiagnostics
import SolarTV.MIR.Transforms.LowerAddressCall
import SolarTV.MIR.Transforms.LowerReturndata
import SolarTV.MIR.Transforms.LowerStorageHeader
import SolarTV.MIR.Transforms.LowerStorageBytes
import SolarTV.MIR.Transforms.LowerStorageLoad
import SolarTV.MIR.Transforms.StorageWordLoop
import SolarTV.MIR.Transforms.LowerPacked
import SolarTV.MIR.Transforms.LowerStaticWord
import SolarTV.MIR.Transforms.CalldataInduction
import SolarTV.MIR.Transforms.ContinuedCounter
import SolarTV.MIR.Transforms.PhaseShaping
import SolarTV.MIR.Transforms.CarrierCopies
import SolarTV.MIR.Transforms.AbortTail
import SolarTV.MIR.Transforms.StorageInduction
import SolarTV.MIR.Transforms.BoundedFill
import SolarTV.MIR.State.LoopStep
import SolarTV.MIR.Transforms.LowerAbiEncode
import SolarTV.MIR.Transforms.LowerAbiEncode.ZeroCopy
import SolarTV.MIR.Transforms.LowerIntegers
import SolarTV.MIR.Transforms.LowerMappingSlots
import SolarTV.MIR.Transforms.LowerUnsignedArithmetic
import SolarTV.MIR.Transforms.LowerSlices
import SolarTV.MIR.Transforms.LowerChecks
import SolarTV.MIR.Transforms.LowerMemoryZero
import SolarTV.MIR.Transforms.LowerAllocStage
import SolarTV.MIR.Transforms.LowerAllocHelper
import SolarTV.MIR.Transforms.CallHandoff
import SolarTV.MIR.Transforms.FlashCallback
import SolarTV.EVMIR.Transforms.SpilledReturn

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

/-- info: 'SolarTV.MIR.State.discharge_abi_obligation' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.discharge_abi_obligation

/-- info: 'SolarTV.MIR.State.unproved_abi_obligation' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.unproved_abi_obligation

/-- info: 'SolarTV.MIR.State.function_normalization_is_not_padding_evidence' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.function_normalization_is_not_padding_evidence

/-- info: 'SolarTV.MIR.State.shift_zero_iff_padding' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.shift_zero_iff_padding

/-- info: 'SolarTV.MIR.State.canonical_uint_shift' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.canonical_uint_shift

/-- info: 'SolarTV.MIR.State.canonical_uint_and' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.canonical_uint_and

/-- info: 'SolarTV.MIR.State.wordBits_widenBits' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.wordBits_widenBits

/-- info: 'SolarTV.MIR.State.wordBits_ite' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.MIR.State.wordBits_ite

/-- info: 'SolarTV.MIR.State.widenBits_ite' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.MIR.State.widenBits_ite

/-- info: 'SolarTV.EVM.Region.swap_across_jump' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Region.swap_across_jump

/-- info: 'SolarTV.Correspondence.expansion_correct' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Correspondence.expansion_correct

/-- info: 'SolarTV.EVM.Region.toTree_correct' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Region.toTree_correct

/-- info: 'SolarTV.EVM.Prefix.contextual' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Prefix.contextual

/-- info: 'SolarTV.EVM.Prefix.sufficient_contextual' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Prefix.sufficient_contextual

/-- info: 'SolarTV.EVM.Prefix.resource' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Prefix.resource

/-- info: 'SolarTV.MIR.Universal.executions_defined' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.Universal.executions_defined

/-- info: 'SolarTV.MIR.Universal.unsupported_is_not_equivalent' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.Universal.unsupported_is_not_equivalent

/-- info: 'SolarTV.MIR.Universal.returned_words_live' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.Universal.returned_words_live

/-- info: 'SolarTV.MIR.Universal.expand_defined' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.Universal.expand_defined

/-- info: 'SolarTV.EVM.Transforms.TailMerge.panic_tail' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Transforms.TailMerge.panic_tail

/-- info: 'SolarTV.MIR.State.bit_or_one' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.bit_or_one

/-- info: 'SolarTV.MIR.State.nat_or_bits' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.nat_or_bits

/-- info: 'SolarTV.MIR.State.ofNat_toNat_shift_right' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.ofNat_toNat_shift_right

/-- info: 'SolarTV.MIR.State.shift_zero' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.State.shift_zero

/-- info: 'SolarTV.EVM.ContextSafety.caller_frame' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.ContextSafety.caller_frame

/-- info: 'SolarTV.EVM.ContextSafety.calldata_frame' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.ContextSafety.calldata_frame

/-- info: 'SolarTV.EVM.ContextSafety.calldata_memory' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.ContextSafety.calldata_memory

/-- info: 'SolarTV.Memory.Projection.read_project' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.read_project

/-- info: 'SolarTV.Memory.Projection.load_project' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.load_project

/-- info: 'SolarTV.Memory.Projection.expand_project' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.expand_project

/-- info: 'SolarTV.Memory.Projection.expanded_eq_of_project_eq' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.expanded_eq_of_project_eq

/-- info: 'SolarTV.Memory.Projection.expansion_charge' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.expansion_charge

/-- info: 'SolarTV.Memory.Projection.load_frame' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.load_frame

/-- info: 'SolarTV.Memory.Projection.hash_instruction' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.hash_instruction

/-- info: 'SolarTV.Memory.Projection.output_instruction' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.output_instruction

/-- info: 'SolarTV.Memory.Projection.full_eq_of_project_and_tail' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.full_eq_of_project_and_tail

/-- info: 'SolarTV.Memory.Projection.store_frame' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.store_frame

/-- info: 'SolarTV.Memory.Projection.store_charge' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.store_charge

/-- info: 'SolarTV.Memory.Projection.copy_frame' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.copy_frame

/-- info: 'SolarTV.Memory.Projection.copy_charge' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.Memory.Projection.copy_charge

/-- info: 'SolarTV.EVM.MemoryPrefix.charged_append' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.MemoryPrefix.charged_append

/-- info: 'SolarTV.EVM.MemoryPrefix.charged_scalar' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.MemoryPrefix.charged_scalar

/-- info: 'SolarTV.EVM.MemoryPrefix.shared_exact' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.MemoryPrefix.shared_exact

/-- info: 'SolarTV.EVM.MemoryPrefix.shared_sufficient' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.MemoryPrefix.shared_sufficient

/-- info: 'SolarTV.MIR.Effects.contextual' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.MIR.Effects.contextual

/-- info: 'SolarTV.EVM.Effects.resource' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Effects.resource

/-- info: 'SolarTV.EVM.Effects.expansion_correct' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Effects.expansion_correct

/-- info: 'SolarTV.MIR.LowerAlloc.free_pointer_request' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerAlloc.free_pointer_request

/-- info: 'SolarTV.MIR.LowerAlloc.constructor_request' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerAlloc.constructor_request

/-- info: 'SolarTV.MIR.LowerAllocPrefix.contextual' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerAllocPrefix.contextual

/-- info: 'SolarTV.EVM.Suffix.scalar_contextual' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.Suffix.scalar_contextual

/-- info: 'SolarTV.EVM.SourceGraph.identity' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.EVM.SourceGraph.identity

/-- info: 'SolarTV.EVM.StackGraph.contextual' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.EVM.StackGraph.contextual

/-- info: 'SolarTV.MIR.FreshHeap.reservation' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.FreshHeap.reservation

/-- info: 'SolarTV.MIR.FreshHeap.query' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.FreshHeap.query

/-- info: 'SolarTV.MIR.FreshHeap.initialized' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.FreshHeap.initialized

/-- info: 'SolarTV.MIR.FreshHeap.inhabited' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.FreshHeap.inhabited

/-- info: 'SolarTV.MIR.TypeDCE.certificate' does not depend on any axioms -/
#guard_msgs in
#print axioms SolarTV.MIR.TypeDCE.certificate

/-- info: 'SolarTV.MIR.DeadSSA.simulation' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.DeadSSA.simulation

/-- info: 'SolarTV.MIR.DeadSlice.make' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.DeadSlice.make

/-- info: 'SolarTV.MIR.DeadSlice.extract' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.DeadSlice.extract

/-- info: 'SolarTV.MIR.LowerAddressCall.memoryObjectArguments' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerAddressCall.memoryObjectArguments

/-- info: 'SolarTV.MIR.LowerAddressCall.forwardSample' depends on axioms: [propext] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerAddressCall.forwardSample

/-- info: 'SolarTV.MIR.LowerReturndata.materialize' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerReturndata.materialize

/-- info: 'SolarTV.MIR.LowerStorageHeader.decode' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerStorageHeader.decode

/-- info: 'SolarTV.MIR.StorageWordLoop.clear_corresponds' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.StorageWordLoop.clear_corresponds

/-- info: 'SolarTV.MIR.LowerReturndata.memoryObjectCall' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.LowerReturndata.memoryObjectCall

/-- info: 'SolarTV.MIR.StorageWordLoop.fullWordsThenPartial' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms SolarTV.MIR.StorageWordLoop.fullWordsThenPartial
