import SolarTV.EVMIR.Transforms.FlashRepayment
import SolarTV.EVMIR.Transforms.MeteredSample

/-! A whole-entry certificate assembled from bytecode segments. The gas
sample is computed from the real residual budget. The pricing probe
changes only the gas field, leaving the sampled stack unchanged. -/

namespace SolarTV.EVM.FlashEntry
open EvmRules SolarTV.Execution State MIR.CallHandoff

def OutOfGas (execution : Run) : Prop :=
  ∃ result, execution = .ok result ∧
    result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0

theorem OutOfGas.rollback {fuel cfg world frame}
    (halt : OutOfGas (run fuel cfg world frame)) :
    ∃ work, State.execute fuel cfg world frame = .ok ⟨.outOfGas,[],world,0,work⟩ := by
  obtain ⟨result,ran,stop,data,_⟩ := halt
  exact ⟨result.work,by simp [State.execute, ran, stop, data, Bind.bind, Except.bind, Pure.pure, Except.pure]⟩

private theorem OutOfGas.addWork {execution : Run} (failed : OutOfGas execution) (work : Nat) :
    OutOfGas (execution.map fun result => {result with work := result.work+work}) := by
  obtain ⟨result,run,stop,data,gas⟩ := failed
  rw [run]
  exact ⟨_,rfl,stop,data,gas⟩

/-- The segment starts at a particular symbolic budget and accepts an
arbitrary continuation. A pricing probe may use a different gas field
in either of the frame templates. -/
structure Segment (cfg : Config) (firstWorld : Journal) (first : Frame)
    (lastWorld : Journal) (last : Frame) (gas work debit : Nat) : Prop where
  paid : debit ≤ gas → ∀ fuel,
    run (fuel+work) cfg firstWorld {first with gas} =
      (run fuel cfg lastWorld {last with gas := gas-debit}).map
        (fun result => {result with work := result.work+work})
  unpaid : gas < debit → ∀ fuel, OutOfGas (run (fuel+work) cfg firstWorld {first with gas})

namespace Segment

theorem metered {cfg firstWorld first lastWorld last gas work debit}
    (trace : MeteredPrefix cfg firstWorld first lastWorld last work debit) :
    Segment cfg firstWorld first lastWorld last gas work debit := by
  constructor
  · intro enough fuel
    rw [trace.paid _ _ enough]
    cases run fuel cfg lastWorld {last with gas := gas-debit} <;> rfl
  · intro short fuel
    obtain ⟨result,ran,stop,data,remaining,_⟩ := trace.unpaid fuel gas short
    exact ⟨result,ran,stop,data,remaining⟩

theorem token {cfg world frame gas} (site : FlashRepayment.Site cfg world frame) (word : gas < 2^256) :
    Segment cfg world frame (entered site.request world) site.returned gas 8 site.debit :=
  ⟨fun enough fuel => (FlashRepayment.paid site).run fuel gas enough word,
    fun short fuel => FlashRepayment.unpaid site fuel gas word short⟩

theorem pricedToken {cfg world frame gas} (site : FlashRepayment.PolicySite cfg world frame)
    (word : gas < 2^256) :
    Segment cfg world frame site.child.journal site.returned gas (site.child.work+2) site.debit :=
  ⟨fun enough fuel => site.paid.run fuel gas enough word, fun short fuel => site.unpaid fuel gas word short⟩

theorem borrower (cfg : Config) (world : Journal) (frame : Frame)
    (request : Request) (tail : Stack) (gas : Nat)
    (word : gas < 2^256) (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (stopSchema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (opcode : frame.code[frame.pc]? = some 0xf1)
    (shape : frame.stack = request.gas :: (request.args ++ tail))
    (room : tail.length ≤ 1017) (depth : frame.environment.depth < 1024)
    (input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory)
    (output : expand frame.memory 0 0 = .ok frame.memory)
    (code : (destination request world).bytes = [0])
    (ordinary : precompile cfg.fork (request.destination.setWidth 160) = false) :
    Segment cfg world frame (entered request world)
      {frame with pc := frame.pc+1, stack := 1 :: tail, returnData := []}
      gas 2 (charge cfg request world) := by
  obtain ⟨paid,unpaid⟩ := funded_stop_call cfg world frame request tail fork known
    callSchema stopSchema opcode shape room depth input output code ordinary
  exact ⟨fun enough fuel => paid.run fuel gas enough word,
    fun short fuel => ⟨_,unpaid (fuel+1) gas short,rfl,rfl,rfl⟩⟩

/-- The retained GAS word covers the remaining caller balance. A funded
empty-reverting child uses four gas and the caller resumes with a zero
success flag. An underfunded child leaves the caller unable to pay ISZERO. -/
theorem revertingBorrower (cfg : Config) (world : Journal) (frame : Frame)
    (request : Request) (tail : Stack) (gas : Nat)
    (requested : gas ≤ request.gas.toNat) (fork : cfg.fork = .cancun)
    (known : cfg.unknownCode = none) (callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (zero : available cfg 0x5f = ⟨true,2,0,0,1⟩)
    (revertOp : available cfg 0xfd = ⟨true,0,0,2,0⟩)
    (test : available cfg 0x15 = ⟨true,3,0,1,1⟩)
    (opcode : frame.code[frame.pc]? = some 0xf1) (nextOp : frame.code[frame.pc+1]? = some 0x15)
    (shape : frame.stack = request.gas :: (request.args ++ tail))
    (room : tail.length ≤ 1017) (depth : frame.environment.depth < 1024)
    (input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory)
    (output : expand frame.memory 0 0 = .ok frame.memory)
    (code : (destination request world).bytes = CallRefinement.emptyRevertCode)
    (ordinary : precompile cfg.fork (request.destination.setWidth 160) = false) :
    Segment cfg world frame (entered request world)
      {frame with pc := frame.pc+1, stack := 0 :: tail, returnData := []}
      gas 4 (charge cfg request world+4) := by
  let fee := charge cfg request world
  let message := request.message frame.memory
  let target := destination request world
  let checkpoint := entered request world
  let parent := {frame with pc := frame.pc+1, stack := tail, gas := gas-fee}
  let signal := Step.call message 0 0 request.gas.toNat target checkpoint parent
  let resumed := {frame with pc := frame.pc+1, stack := 0 :: tail, returnData := []}
  have actual : instruction cfg world {frame with gas} =
      if gas < fee then stepExhausted world else .ok signal := by
    have step := prepare cfg {frame with gas} world request tail frame.code.length
      (pushValue frame.code frame.pc) (validJump frame.code) fork known callSchema
      (List.getElem?_eq_some_iff.mp opcode).1 shape room input output
    change instructionWithImage cfg world {frame with gas} frame.code.length
      (frame.code[frame.pc]?.getD 0) (pushValue frame.code frame.pc) (validJump frame.code) = _
    rw [opcode]
    exact step
  have admitted : (decide (parent.environment.depth ≥ 1024) ||
      ((message.kind == .call || message.kind == .callcode) &&
       (account checkpoint parent.environment.address).balance.ult message.value)) = false := by
    simp [parent, message, Request.message, Nat.not_le_of_gt depth, BitVec.ult]
  have codeEq : target = ⟨request.destination.setWidth 160,CallRefinement.emptyRevertCode,false⟩ := by
    exact congrArg (fun bytes => (⟨request.destination.setWidth 160,bytes,false⟩ : ExecutionCode)) code
  have warm : warmAddress checkpoint message.destination = checkpoint :=
    MIR.CallDebit.warmTwice world _
  have empty : writeBytes frame.memory 0 [] = frame.memory :=
    writeBytes_existing _ _ _ (readBytes_zero _ _)
  constructor
  · intro enough fuel
    have feePaid : ¬ gas < fee := by dsimp [fee] at *; omega
    have supplied : 4 ≤ min request.gas.toNat (parent.gas-parent.gas/64) := by
      simp only [parent]
      dsimp [fee] at *
      omega
    let reply : MessageOutcome := ⟨0,[],checkpoint,0,3⟩
    have advanceCall := CallRefinement.stable_zero_value_call cfg (run (fuel+3) cfg)
      message 0 0 request.gas.toNat target checkpoint parent reply 4 fork rfl admitted supplied
      (fun quantity paid => by
        rw [warm, codeEq]
        exact CallPolicy.revertingBorrowerPaid cfg checkpoint frame.environment
          (request.destination.setWidth 160) (request.payload frame.memory) fuel quantity
          known depth ordinary zero revertOp paid)
    rw [show fuel+4 = (fuel+3)+1 by omega,
      GasTrace.run_signal (fuel+3) (by simpa only [feePaid, ite_false] using actual), advanceCall]
    simp only [reply, parent, List.take_zero, empty, Bind.bind, Except.bind,
      Nat.sub_sub]
    change (do
      let result ← run fuel cfg checkpoint {resumed with gas := gas-(fee+4)}
      return {result with work := result.work+4}) =
      (run fuel cfg checkpoint {resumed with gas := gas-(fee+4)}).map _
    cases run fuel cfg checkpoint {resumed with gas := gas-(fee+4)} <;> rfl
  · intro short fuel
    by_cases insufficient : gas < fee
    · rw [show fuel+4 = (fuel+3)+1 by omega,
        run_done (fuel+3) (by simpa only [insufficient, ite_true, stepExhausted] using actual)]
      exact ⟨_,rfl,rfl,rfl,rfl⟩
    have low : gas-fee < 4 := by dsimp [fee] at *; omega
    have forward : Calls.forwardGas cfg.fork parent.gas request.gas.toNat (Calls.hasValue message) =
        some ⟨gas-fee,gas-fee⟩ := by
      have cap : (gas-fee)/64 = 0 := by omega
      have bounded : gas-fee ≤ request.gas.toNat := by omega
      simp [Calls.forwardGas, fork, Fork.atLeast, Fork.ordinal, message, Request.message, parent,
        Calls.hasValue, cap, Nat.min_eq_right bounded]
    obtain ⟨spent, work, child⟩ := CallPolicy.revertingBorrowerUnpaid cfg checkpoint frame.environment
      (request.destination.setWidth 160) (request.payload frame.memory) fuel (gas-fee)
      known depth ordinary zero revertOp low
    have currentChild : executeCall (run (fuel+3) cfg) cfg checkpoint parent.environment message target
        (gas-fee) = .ok ⟨0,[],checkpoint,0,spent⟩ := by
      rw [codeEq]
      exact child
    have advanced : advance cfg (run (fuel+3) cfg) signal =
        .ok (.inr (spent,checkpoint,{resumed with gas := 0})) := by
      simp [signal, advance, admitted, forward, warm, currentChild, parent, resumed, empty,
        Bind.bind, Except.bind, Pure.pure, Except.pure]
    have fits : ¬ 1024 < tail.length+1 := by omega
    have exhausted : instruction cfg checkpoint {resumed with gas := 0} = stepExhausted checkpoint := by
      simp [resumed, instruction, instructionWithImage, nextOp, test,
        Nat.not_le_of_gt (List.getElem?_eq_some_iff.mp nextOp).1, pureOp, fits]
    rw [show fuel+4 = (fuel+3)+1 by omega,
      GasTrace.run_signal (fuel+3) (by simpa only [insufficient, ite_false] using actual), advanced]
    simp only [Bind.bind, Except.bind]
    rw [show fuel+3-spent = (fuel+3-spent-1)+1 by omega, run_done _ exhausted]
    exact ⟨_,rfl,rfl,rfl,rfl⟩

theorem sample (cfg : Config) (world : Journal) (frame : Frame) (gas probe : Nat)
    (opcode : frame.code[frame.pc]? = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩) (space : frame.stack.length < 1024) :
    Segment cfg world frame world
      {(MessageBoundary.afterGas {frame with gas}) with gas := probe} gas 1 2 := by
  have actual := MessageBoundary.sample cfg world {frame with gas} opcode schema space
  constructor
  · intro enough fuel
    have step := run_next fuel (by simpa only [Nat.not_lt.mpr enough, ite_false] using actual)
    rw [step]
    change _ = (run fuel cfg world (MessageBoundary.afterGas {frame with gas})).map _
    cases run fuel cfg world (MessageBoundary.afterGas {frame with gas}) <;> rfl
  · intro short fuel
    exact ⟨_,run_done fuel (by simpa only [short, ite_true, stepExhausted] using actual),rfl,rfl,rfl⟩

theorem append {cfg w₀ w₁ w₂ f₀ f₁ f₂ gas left right a b}
    (head : Segment cfg w₀ f₀ w₁ f₁ gas left a)
    (tail : Segment cfg w₁ f₁ w₂ f₂ (gas-a) right b) :
    Segment cfg w₀ f₀ w₂ f₂ gas (right+left) (a+b) := by
  constructor
  · intro enough fuel
    rw [show fuel+(right+left) = fuel+right+left by omega,
      head.paid (by omega), tail.paid (by omega), Nat.sub_sub]
    cases run fuel cfg w₂ {f₂ with gas := gas-(a+b)} <;> simp [Except.map, Nat.add_assoc]
  · intro short fuel
    rw [show fuel+(right+left) = fuel+right+left by omega]
    by_cases early : gas < a
    · exact head.unpaid early _
    · rw [head.paid (by omega)]
      exact (tail.unpaid (by omega) _).addWork left

/-- Finish the checked whole-entry route at its bound STOP or REVERT. -/
theorem exit {cfg firstWorld first lastWorld last gas work debit}
    (trace : Segment cfg firstWorld first lastWorld last gas work debit)
    (result : Result)
    (halt : ∀ balance, instruction cfg lastWorld {last with gas := balance} =
      .ok (.done {result with gas := balance}))
    (fuel : Nat) :
    let execution := run (fuel+1+work) cfg firstWorld {first with gas}
    if gas < debit then OutOfGas execution
    else execution = .ok {result with gas := gas-debit, work := result.work+1+work} := by
  by_cases short : gas < debit
  · simpa only [short, ite_true] using trace.unpaid short (fuel+1)
  · dsimp only
    rw [ite_eq_right short, trace.paid (by omega), run_done fuel (halt _)]
    rfl

end Segment

/-- The ordinary ABI representation of flashLoan(address,uint256,bytes). -/
def calldata (asset : Address) (amount : Word) (data : List Byte) : List Byte :=
  [0xe0,0x23,0x2b,0x42] ++ wordBytes (asset.setWidth 256) ++ wordBytes amount ++
    wordBytes 96 ++ wordBytes (BitVec.ofNat 256 data.length) ++ data ++
    List.replicate ((32-data.length%32)%32) 0

def abiFrame (image : List Byte) (env : World.Environment)
    (asset : Address) (amount : Word) (data : List Byte) (probe : Nat) : Frame :=
  ⟨{env with input := calldata asset amount data},image,0,[],[],[],probe⟩

end SolarTV.EVM.FlashEntry
