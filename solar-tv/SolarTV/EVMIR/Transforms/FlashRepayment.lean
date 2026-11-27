import SolarTV.EVMIR.State.CallPolicy
import SolarTV.EVMIR.State.FundedTrace

/-! Morpho's repayment with the return-true token policy. A short child
receives all the available gas because the budget is below 16. The
parent resumes at RETURNDATASIZE with zero gas and exhausts there. -/

namespace SolarTV.EVM.FlashRepayment
open EvmRules SolarTV.Execution State MIR.CallHandoff

structure Site (cfg : Config) (world : Journal) (frame : Frame) where
  request : Request
  tail : Stack
  fork : cfg.fork = .cancun
  known : cfg.unknownCode = none
  gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩
  callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩
  sizeSchema : available cfg 0x3d = ⟨true,2,0,0,1⟩
  push : available cfg 0x60 = ⟨true,3,0,0,1⟩
  zero : available cfg 0x5f = ⟨true,2,0,0,1⟩
  store : available cfg 0x52 = ⟨true,3,0,2,0⟩
  returnOp : available cfg 0xf3 = ⟨true,0,0,2,0⟩
  gasOp : frame.code[frame.pc]? = some 0x5a
  callOp : frame.code[frame.pc+1]? = some 0xf1
  sizeOp : frame.code[frame.pc+2]? = some 0x3d
  shape : frame.stack = request.args ++ tail
  room : tail.length+6 < 1024
  depth : frame.environment.depth < 1024
  input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory
  output : expand frame.memory 0 0 = .ok frame.memory
  code : (destination request world).bytes = CallRefinement.returnTrueCode
  ordinary : precompile cfg.fork (request.destination.setWidth 160) = false

def Site.debit {cfg : Config} {world : Journal} {frame : Frame}
    (site : Site cfg world frame) : Nat :=
  2+charge cfg site.request world+16

def Site.returned {cfg : Config} {world : Journal} {frame : Frame}
    (site : Site cfg world frame) : Frame :=
  {frame with pc := frame.pc+2, stack := 1 :: site.tail, returnData := wordBytes 1}

theorem paid (site : Site cfg world frame) :
    FundedTrace cfg world frame (entered site.request world) site.returned 8 site.debit site.debit :=
  funded_return_true cfg world frame site.request site.tail site.fork site.known
    site.gasSchema site.callSchema site.push site.zero site.store site.returnOp
    site.gasOp site.callOp site.shape site.room site.depth site.input site.output site.code site.ordinary

theorem unpaid (site : Site cfg world frame) (fuel gas : Nat) (word : gas < 2^256)
    (short : gas < site.debit) :
    ∃ result, run (fuel+8) cfg world {frame with gas} = .ok result ∧
      result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0 := by
  let request : Request := {site.request with gas := BitVec.ofNat 256 (gas-2)}
  let caller := MessageBoundary.afterGas {frame with gas}
  let fee := charge cfg site.request world
  have space : frame.stack.length < 1024 := by
    have room := site.room
    simp [site.shape, Request.args]
    omega
  have gasAction := MessageBoundary.sample cfg world {frame with gas} site.gasOp site.gasSchema space
  change instruction cfg world {frame with gas} = (if gas < 2 then stepExhausted world
    else .ok (.next world caller)) at gasAction
  by_cases gasShort : gas < 2
  · rw [show fuel+8 = (fuel+7)+1 by omega,
      run_done (fuel+7) (by simpa only [gasShort, ite_true, stepExhausted] using gasAction)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  rw [show fuel+8 = (fuel+7)+1 by omega,
      run_next (fuel+7) (by simpa only [gasShort, ite_false] using gasAction)]
  obtain ⟨within,_⟩ := List.getElem?_eq_some_iff.mp site.callOp
  have shape : caller.stack = request.gas :: (request.args ++ site.tail) := by
    simp [caller, MessageBoundary.afterGas, request, Request.args, site.shape]
  have issued := prepare cfg caller world request site.tail frame.code.length
    (pushValue caller.code caller.pc) (validJump caller.code)
    site.fork site.known site.callSchema within shape (by have := site.room; omega) site.input site.output
  have fetched : instruction cfg world caller =
      instructionWithImage cfg world caller frame.code.length 241
        (pushValue caller.code caller.pc) (validJump caller.code) := by
    change instructionWithImage cfg world caller frame.code.length
      (frame.code[frame.pc+1]?.getD 0) (pushValue caller.code caller.pc) (validJump caller.code) = _
    rw [site.callOp]
    rfl
  let parent := {frame with pc := frame.pc+2, stack := site.tail, gas := gas-2-fee}
  let signal := Step.call (request.message frame.memory) 0 0 request.gas.toNat
    (destination request world) (entered request world) parent
  have exactAction : instruction cfg world caller =
      if gas-2 < fee then stepExhausted world else .ok signal := by
    rw [fetched, issued]
    rfl
  by_cases parentShort : gas-2 < fee
  · have terminal := run_done (fuel+6)
      (by simpa only [parentShort, ite_true, stepExhausted] using exactAction)
    rw [show fuel+7 = (fuel+6)+1 by omega, terminal]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  have feeEq : site.debit = 2+fee+16 := rfl
  let supplied := gas-2-fee
  have childShort : supplied < 16 := by dsimp [supplied]; omega
  have cap : supplied/64 = 0 := by omega
  have requestGas : request.gas.toNat = gas-2 := by
    simp [request, Nat.mod_eq_of_lt (by omega : gas-2 < 2^256)]
  have forwarded : Calls.forwardGas cfg.fork parent.gas request.gas.toNat
      (Calls.hasValue (request.message frame.memory)) = some ⟨supplied,supplied⟩ := by
    rw [forward_eq cfg site.fork]
    have covered : supplied ≤ gas-2 := Nat.sub_le ..
    simp only [forward, show parent.gas = supplied from rfl, requestGas,
      cap, Nat.sub_zero, Nat.min_eq_right covered]
  have admitted : (decide (parent.environment.depth ≥ 1024) ||
      (((request.message frame.memory).kind == .call || (request.message frame.memory).kind == .callcode) &&
       (account (entered request world) parent.environment.address).balance.ult
         (request.message frame.memory).value)) = false := by
    simp [parent, Request.message, Nat.not_le_of_gt site.depth, BitVec.ult]
  obtain ⟨spent, limit, response⟩ := CallPolicy.token_exhausted cfg (entered request world)
    frame.environment (request.destination.setWidth 160) (request.payload frame.memory) fuel supplied
    site.known site.depth site.ordinary site.push site.zero site.store site.returnOp childShort
  have code : destination request world =
      ⟨request.destination.setWidth 160,CallRefinement.returnTrueCode,false⟩ := by
    unfold destination
    exact congrArg (fun bytes => (⟨request.destination.setWidth 160,bytes,false⟩ : ExecutionCode)) site.code
  let resumed := {frame with pc := frame.pc+2, stack := 0 :: site.tail, returnData := [], gas := 0}
  have emptyWrite : writeBytes frame.memory 0 [] = frame.memory :=
    writeBytes_existing _ _ _ (readBytes_zero _ _)
  have checkpoint : warmAddress (entered request world) (request.message frame.memory).destination =
      entered request world := MIR.CallDebit.warmTwice world _
  have child : executeCall (run (fuel+6) cfg) cfg (entered request world) parent.environment
      (request.message frame.memory) (destination request world) supplied =
      .ok ⟨0,[],entered request world,0,spent⟩ := by
    rw [code]
    exact response
  have zeroGas : parent.gas-supplied = 0 := Nat.sub_self supplied
  have advanced : advance cfg (run (fuel+6) cfg) signal =
      .ok (.inr (spent,entered request world,resumed)) := by
    simp only [signal, advance, admitted, Bool.false_eq_true, ite_false, forwarded,
      checkpoint, child, List.take_zero,
      Bind.bind, Except.bind, Pure.pure, Except.pure, zeroGas, Nat.add_zero]
    simp [parent, resumed, emptyWrite]
  have overflow : ¬ 1024 < site.tail.length+1+1 := by have := site.room; omega
  have exhausted : instruction cfg (entered request world) resumed =
      stepExhausted (entered request world) := by
    simp [resumed, instruction, instructionWithImage, site.sizeOp, site.sizeSchema,
      Nat.not_le_of_gt (List.getElem?_eq_some_iff.mp site.sizeOp).1,
      pureOp, overflow]
  rw [show fuel+7 = (fuel+6)+1 by omega,
    GasTrace.run_signal (fuel+6) (by simpa only [parentShort, ite_false] using exactAction), advanced]
  simp only [Bind.bind, Except.bind]
  have tailFuel : fuel+6-spent = (fuel+6-spent-1)+1 := by omega
  rw [tailFuel, run_done _ exhausted]
  exact ⟨_,rfl,rfl,rfl,rfl⟩

/-- A bound STOP preserves the gas of the returned parent. -/
theorem stop (cfg : Config) (world : Journal) (frame : Frame)
    (opcode : frame.code[frame.pc]? = some 0)
    (schema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (room : frame.stack.length ≤ 1024) (gas : Nat) :
    instruction cfg world {frame with gas} = .ok (.done ⟨.success,[],world,gas,0⟩) := by
  simp [instruction, instructionWithImage, opcode, schema,
    Nat.not_le_of_gt (List.getElem?_eq_some_iff.mp opcode).1, pureOp, Nat.not_lt.mpr room]

/-- Compose the priced encoder, sampled repayment and priced parent suffix.
Each shortfall halts the parent. The funded path keeps the journal and exact
remaining balance of the reached STOP. -/
theorem parent_exit {cfg : Config} {startWorld repayWorld endWorld : Journal}
    {start repay last : Frame} {preCount preDebit postCount postDebit : Nat}
    (prelude : MeteredPrefix cfg startWorld start repayWorld repay preCount preDebit)
    (site : Site cfg repayWorld repay)
    (suffix : MeteredPrefix cfg (entered site.request repayWorld) site.returned endWorld
      last postCount postDebit)
    (halt : ∀ gas, instruction cfg endWorld {last with gas} = .ok (.done ⟨.success,[],endWorld,gas,0⟩))
    (fuel gas : Nat) (word : gas < 2^256) :
    let debit := preDebit+site.debit+postDebit
    let execution := run (fuel+1+postCount+8+preCount) cfg startWorld {start with gas}
    if gas < debit then
      ∃ result, execution = .ok result ∧ result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else execution = .ok ⟨.success,[],endWorld,gas-debit,1+postCount+8+preCount⟩ := by
  dsimp only
  by_cases preShort : gas < preDebit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas,_⟩ := prelude.unpaid (fuel+1+postCount+8) gas preShort
    exact ⟨result,ran,stop,data,gas⟩
  rw [prelude.paid (fuel+1+postCount+8) gas (by omega)]
  by_cases repayShort : gas-preDebit < site.debit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas⟩ :=
      unpaid site (fuel+1+postCount) (gas-preDebit) (by omega) repayShort
    rw [ran]
    exact ⟨_,rfl,stop,data,gas⟩
  rw [(paid site).run (fuel+1+postCount) (gas-preDebit) (by omega) (by omega)]
  by_cases postShort : gas-preDebit-site.debit < postDebit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas,_⟩ :=
      suffix.unpaid (fuel+1) (gas-preDebit-site.debit) postShort
    rw [ran]
    exact ⟨_,rfl,stop,data,gas⟩
  · have total : ¬ gas < preDebit+site.debit+postDebit := by omega
    rw [ite_eq_right total, suffix.paid_halt (fun rest => ⟨.success,[],endWorld,rest,0⟩)
      halt fuel (gas-preDebit-site.debit) (by omega)]
    simp [Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map, Nat.sub_sub]

end SolarTV.EVM.FlashRepayment
