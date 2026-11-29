import BackendAdapter.Mir

/-! A certificate for a path of native EthLib frame steps. Each step checks its
own opcode, gas charge, and state update. The path theorem applies at every
starting gas, including when the first unpaid instruction exhausts it. -/
namespace BackendAdapter
open EthLib.Base EthLib.Execution.State EthLib.Execution.Evm
open SolarTVBackend.EVM.State (Stop Result)
set_option autoImplicit false

structure Observation where
  stop : Stop
  output : List Byte
  gas : Nat
  deriving DecidableEq

def project (result : Result) : Observation := ⟨result.stop, result.data, result.gas⟩

abbrev EthFrame := EthLib.Execution.Evm.Evm .dencun Nat

def stopOf : Option EvmError → Stop
  | none => .success
  | some .revert => .reverted
  | some .outOfGas => .outOfGas
  | _ => .exception

def observe (frame : EthFrame) : Observation :=
  ⟨stopOf frame.error, bytes frame.output, frame.gas⟩

def frameAt (initial : EthFrame) (pc : Nat) (stack : Stack) (memory : ByteArray) :
    EthFrame :=
  {initial with pc, stack, memory}

def ended (frame : EthFrame) (data : ByteArray) (error : Option EvmError) :
    EthFrame :=
  {frame with output := data, error, running := false}

theorem observe_ended (frame : EthFrame) (data : ByteArray) (error : Option EvmError)
    (gas : Nat) : observe {ended frame data error with gas} =
      ⟨stopOf error, bytes data, gas⟩ := rfl

def run (limit : Nat) (children : MessageRunner .dencun Nat limit) (frame : EthFrame)
    (fits : frame.gas ≤ limit) :
    Except EvmError EthFrame :=
  runFrame (step .dencun) (step_decreases .dencun) limit children frame fits

theorem stepAt {frame : EthFrame} {op : Op}
    {execute : EthFrame → Except EvmError EthFrame}
    (inCode : frame.pc < frame.code.size)
    (decoded : Op.ofByte .dencun frame.code[frame.pc] = some op)
    (selected : instruction .dencun op = some execute) :
    step .dencun frame = .next <$> execute frame := by
  simp only [step, dite_eq_left inCode, decoded, selected]

theorem memoryExtend_zero (memory : ByteArray) : memoryExtend memory 0 = memory := by
  change memory ++ ByteArray.empty = memory
  simp

theorem writeWord_zero (word : Word) :
    memoryWrite (memoryExtend ByteArray.empty 32) 0
      (EthLib.Execution.Evm.wordBytes word) = EthLib.Execution.Evm.wordBytes word := by
  rw [memoryWrite, size_wordBytes, ite_eq_right (by decide : ¬ (32 : Nat) = 0)]
  change ByteArray.empty ++ EthLib.Execution.Evm.wordBytes word ++ ByteArray.empty = _
  simp

theorem readWord_zero (word : Word) :
    memoryReadBytes (EthLib.Execution.Evm.wordBytes word) 0 32 =
      EthLib.Execution.Evm.wordBytes word := by
  change (EthLib.Execution.Evm.wordBytes word).extract 0 32 = _
  rw [← size_wordBytes word, ByteArray.extract_zero_size]

def Transition (before after : EthFrame) (fee : Nat) : Prop :=
  ∀ gas, step .dencun {before with gas} =
    if gas < fee then .error .outOfGas
    else .ok (.next {after with gas := gas - fee})

inductive Path : EthFrame → List Nat → EthFrame → Prop where
  | done {frame : EthFrame} (stopped : frame.running = false) : Path frame [] frame
  | next {before after final : EthFrame} {fee : Nat} {rest : List Nat}
      (running : before.running = true)
      (check : Transition before after fee)
      (state : after.state = before.state) (substate : after.substate = before.substate)
      (tail : Path after rest final) : Path before (fee :: rest) final

theorem Path.run {before final : EthFrame} {charges : List Nat}
    (path : Path before charges final) (limit : Nat)
    (children : MessageRunner .dencun Nat limit) (gas : Nat) (fits : gas ≤ limit) :
    ∃ exit, run limit children {before with gas} fits = .ok exit ∧
      exit.state = before.state ∧ exit.substate = before.substate ∧
      observe exit =
        if gas < charges.sum then ⟨.outOfGas, [], 0⟩
        else observe {final with gas := gas - charges.sum} := by
  induction path generalizing gas with
  | @done frame stopped =>
    refine ⟨{frame with gas}, ?_, rfl, rfl, by simp⟩
    unfold BackendAdapter.run
    rw [runFrame.eq_def]
    simp [stopped]
  | @next before after final fee rest running check state substate tail ih =>
    by_cases paid : gas < fee
    · have short : gas < (fee :: rest).sum := by simp only [List.sum_cons]; omega
      have failed := check gas
      rw [ite_eq_left paid] at failed
      refine ⟨exceptionalHalt {before with gas} .outOfGas, ?_, rfl, rfl, ?_⟩
      · unfold BackendAdapter.run
        rw [runFrame.eq_def]
        rw [dite_eq_left running]
        split <;> rename_i matched <;> rw [failed] at matched <;> cases matched
        rfl
      · rw [ite_eq_left short]
        rfl
    · have good := check gas
      rw [ite_eq_right paid] at good
      obtain ⟨exit, ran, stateEq, substateEq, observed⟩ :=
        ih (gas - fee) (Nat.le_trans (Nat.sub_le ..) fits)
      refine ⟨exit, ?_, stateEq.trans state, substateEq.trans substate, ?_⟩
      · unfold BackendAdapter.run at ran ⊢
        rw [runFrame.eq_def]
        rw [dite_eq_left running]
        split <;> rename_i matched <;> rw [good] at matched <;> cases matched
        exact ran
      · rw [List.sum_cons]
        by_cases short : gas < fee + rest.sum
        · rw [ite_eq_left short]
          rwa [ite_eq_left (show gas - fee < rest.sum by omega)] at observed
        · rw [ite_eq_right short]
          rwa [ite_eq_right (show ¬gas - fee < rest.sum by omega), Nat.sub_sub] at observed

end BackendAdapter
