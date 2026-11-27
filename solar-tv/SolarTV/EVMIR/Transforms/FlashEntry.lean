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
