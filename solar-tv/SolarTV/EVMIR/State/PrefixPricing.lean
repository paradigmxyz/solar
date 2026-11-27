import SolarTV.EVMIR.State.MeteredPrefix

/-! Meter an ordinary instruction from a paid probe. The result stack and
journal are independent of the probe's balance. GAS is handled before this
prefix and external messages end it. -/

namespace SolarTV.EVM.State.PrefixPricing
open EvmRules SolarTV.Execution

private def Stable (world : Journal) (action : Nat → Action) : Prop :=
  ∀ reference nextWorld after, action reference = .ok (.next nextWorld after) →
    ∀ balance, action balance =
      if balance < reference-after.gas then stepExhausted world
      else .ok (.next nextWorld {after with gas := balance-(reference-after.gas)})

private theorem noNext (world : Journal) (action : Action)
    (stopped : ∀ journal frame, action ≠ .ok (.next journal frame)) :
    Stable world (fun _ => action) := by
  intro _ journal frame reached
  exact False.elim (stopped journal frame reached)

private theorem fixed (world journal : Journal) (frame : Frame) (charge : Nat) :
    Stable world (fun gas => if gas < charge then stepExhausted world
      else .ok (.next journal {frame with gas := gas-charge})) := by
  intro reference nextWorld after reached balance
  by_cases short : reference < charge
  · simp [short, stepExhausted] at reached
  · simp only [short, ite_false, Except.ok.injEq, Step.next.injEq] at reached
    obtain ⟨rfl,rfl⟩ := reached
    have debit : reference-(reference-charge) = charge := by omega
    rw [debit]

private theorem fixedNext (world journal : Journal) (frame : Frame) (stack : EVM.Stack)
    (charge : Nat) :
    Stable world (fun gas => if gas < charge then stepExhausted world else
      next journal {frame with gas := gas-charge} stack) :=
  fixed world journal {frame with pc := frame.pc+1, stack} charge

private theorem checkedNext (world journal : Journal) (frame : Frame) (stack : Option EVM.Stack)
    (charge : Nat) :
    Stable world (fun gas => if gas < charge then stepExhausted world else
      match stack with
      | none => stepFailed world
      | some output => next journal {frame with gas := gas-charge} output) := by
  cases stack with
  | none =>
    intro reference nextWorld after paid
    by_cases short : reference < charge <;> simp [short, stepExhausted, stepFailed] at paid
  | some output => exact fixedNext world journal frame output charge

/-- Prefix operations with a fixed charge for a given live
stack, memory and journal. Control transfers are priced before they branch. -/
def admitted (opcode : Nat) : Bool :=
  (pureOp opcode).isSome || (0x60 ≤ opcode && opcode ≤ 0x9f) ||
    [0x20, 0x30, 0x33, 0x34, 0x35, 0x36, 0x37, 0x3b, 0x3d, 0x3e, 0x42, 0x46, 0x50, 0x51, 0x52, 0x54,
      0x56, 0x57, 0x5b, 0x5f, 0xa3].contains opcode

private theorem memoryNext (world : Journal) (journal : List Byte → Journal) (frame : Frame)
    (charge offset count : Nat) (update : List Byte → Frame) :
    Stable world (fun gas => withMemory world {frame with gas} charge offset count
      (fun grown => .ok (.next (journal grown.memory) {update grown.memory with gas := grown.gas}))) := by
  cases growth : expand frame.memory offset count with
  | error reason =>
    intro reference nextWorld after ran
    simp only [withMemory, growth, Bind.bind, Except.bind] at ran
    split at ran <;> simp [stepExhausted] at ran
  | ok memory =>
    simpa only [withMemory, growth, Bind.bind, Except.bind] using
      fixed world (journal memory) (update memory) (charge + memoryCharge frame.memory offset count)

private theorem guarded (world : Journal) (charge : Nat) (failure : Action)
    (stops : ∀ journal frame, failure ≠ .ok (.next journal frame)) :
    Stable world (fun gas => if gas < charge then stepExhausted world else failure) := by
  intro reference journal frame reached
  by_cases short : reference < charge
  · simp [short, stepExhausted] at reached
  · exact False.elim (stops journal frame (by simpa only [short, ite_false] using reached))

set_option maxHeartbeats 4000000 in
private theorem instruction_stable (cfg : Config) (world : Journal) (frame : Frame)
    (length : Nat) (byte : Byte) (immediate : Nat → Word) (jump : Word → Bool)
    (fork : cfg.fork = .cancun) (allowed : admitted byte.toNat = true) :
    Stable world (fun gas =>
      instructionWithImage cfg world {frame with gas} length byte immediate jump) := by
  generalize opcodeEq : byte.toNat = opcode at *
  cases frame with
  | mk env code pc stack memory returnData startGas =>
    dsimp only at *
    have preAmsterdam : cfg.fork.atLeast .amsterdam = false := by rw [fork]; decide
    simp only [instructionWithImage, opcodeEq, preAmsterdam, Bool.false_and,
      Bool.false_eq_true, ite_false]
    let live : Frame := ⟨env,code,pc,stack,memory,returnData,startGas⟩
    by_cases outside : length ≤ pc
    · simp only [ite_eq_left outside]
      intro reference journal frame reached
      cases reached
    simp only [ite_eq_right outside]
    by_cases unavailable : (!(available cfg opcode).available) = true
    · simp only [unavailable, ite_true]
      exact noNext _ _ (by simp [stepFailed])
    simp only [ite_eq_right unavailable]
    by_cases badStack : (decide (stack.length < (available cfg opcode).inputs) ||
        decide (stack.length - (available cfg opcode).inputs + (available cfg opcode).outputs > 1024)) = true
    · simp only [badStack, ite_true]
      exact noNext _ _ (by simp [stepFailed])
    simp only [ite_eq_right badStack]
    cases pure : pureOp opcode with
    | some op =>
      simp only [Nat.sub_sub]
      exact checkedNext world world live (EVM.step (.ofEnvironment env returnData) op stack) _
    | none =>
      by_cases push : 0x60 ≤ opcode ∧ opcode ≤ 0x7f
      · simp only [ite_eq_left push]
        exact fixed world world
          {live with pc := pc+1+(opcode-0x5f), stack := immediate (opcode-0x5f) :: stack} _
      simp only [ite_eq_right push]
      by_cases permutation : 0x80 ≤ opcode ∧ opcode ≤ 0x9f
      · simp only [ite_eq_left permutation]
        exact checkedNext world world live _ _
      simp only [ite_eq_right permutation]
      have range : ¬(0x60 ≤ opcode ∧ opcode ≤ 0x9f) := by omega
      have cases : opcode = 0x20 ∨ opcode = 0x30 ∨ opcode = 0x33 ∨ opcode = 0x34 ∨ opcode = 0x35 ∨
          opcode = 0x36 ∨ opcode = 0x37 ∨ opcode = 0x3b ∨ opcode = 0x3d ∨ opcode = 0x3e ∨
          opcode = 0x42 ∨ opcode = 0x46 ∨ opcode = 0x50 ∨ opcode = 0x51 ∨ opcode = 0x52 ∨
          opcode = 0x54 ∨ opcode = 0x56 ∨ opcode = 0x57 ∨
          opcode = 0x5b ∨ opcode = 0x5f ∨ opcode = 0xa3 := by
        simpa [admitted, pure, Bool.or_eq_true, decide_eq_true_eq, range] using allowed
      let info := available cfg opcode
      let a := (stack.take info.inputs)[0]?.getD 0
      let b := (stack.take info.inputs)[1]?.getD 0
      let c := (stack.take info.inputs)[2]?.getD 0
      let rest := stack.drop info.inputs
      have encoded : byte = BitVec.ofNat 8 opcode := by
        apply BitVec.eq_of_toNat_eq
        rw [BitVec.toNat_ofNat, ← opcodeEq, Nat.mod_eq_of_lt byte.isLt]
      subst byte
      rcases cases with h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h
      · subst opcode
        exact memoryNext world (fun _ => world) live (info.base+info.dynamic*((b.toNat+31)/32))
          a.toNat b.toNat (fun grown => ⟨env,code,pc+1,Keccak.hash (readBytes grown a.toNat b.toNat) :: rest,
            grown,returnData,startGas⟩)
      · subst opcode
        exact fixedNext world world live (env.address.setWidth 256 :: rest) info.base
      · subst opcode
        exact fixedNext world world live (env.caller.setWidth 256 :: rest) info.base
      · subst opcode
        exact fixedNext world world live (env.value :: rest) info.base
      · subst opcode
        exact fixedNext world world live (readWord env.input a.toNat :: rest) info.base
      · subst opcode
        exact fixedNext world world live (BitVec.ofNat 256 env.input.length :: rest) info.base
      · subst opcode
        exact memoryNext world (fun _ => world) live (info.base + info.dynamic * ((c.toNat+31)/32))
          a.toNat c.toNat (fun grown => ⟨env,code,pc+1,rest,
            writeBytes grown a.toNat (readBytes env.input b.toNat c.toNat),returnData,startGas⟩)
      · subst opcode
        let address := a.setWidth 160
        change Stable world (fun gas => if cfg.unknownCode == some address then .error _ else _)
        by_cases known : (cfg.unknownCode == some address) = true
        · simp only [known, ite_true]
          exact noNext _ _ (by simp)
        simp only [ite_eq_right known]
        exact fixedNext world (warmAddress world address) live
          (BitVec.ofNat 256 (account world address).code.length :: rest) _
      · subst opcode
        exact fixedNext world world live (BitVec.ofNat 256 returnData.length :: rest) info.base
      · subst opcode
        change Stable world (fun gas =>
          if (true && decide (b.toNat+c.toNat > returnData.length)) = true then
            stepFailed world else _)
        simp only [Bool.true_and, decide_eq_true_eq]
        by_cases invalid : b.toNat+c.toNat > returnData.length
        · simp only [ite_eq_left invalid]
          exact noNext _ _ (by simp [stepFailed])
        simp only [ite_eq_right invalid]
        exact memoryNext world (fun _ => world) live (info.base + info.dynamic * ((c.toNat+31)/32))
          a.toNat c.toNat (fun grown => ⟨env,code,pc+1,rest,
            writeBytes grown a.toNat (readBytes returnData b.toNat c.toNat),returnData,startGas⟩)
      · subst opcode
        exact fixedNext world world live (environmentValue cfg 0x42 a :: rest) info.base
      · subst opcode
        exact fixedNext world world live (environmentValue cfg 0x46 a :: rest) info.base
      · subst opcode
        exact fixedNext world world live rest info.base
      · subst opcode
        exact memoryNext world (fun _ => world) live info.base a.toNat 32
          (fun grown => {live with pc := pc+1, stack := readWord grown a.toNat :: rest, memory := grown})
      · subst opcode
        exact memoryNext world (fun _ => world) live info.base a.toNat 32
          (fun grown => ⟨env,code,pc+1,rest,writeBytes grown a.toNat (wordBytes b),
            returnData,startGas⟩)
      · subst opcode
        exact fixedNext world (warmSlot world env.address a) live
          (slotsRead (account world env.address).storage a :: rest)
          (Storage.readPrice cfg.fork (world.warmSlots.contains (env.address,a)))
      · subst opcode
        change Stable world (fun gas => if gas < info.base then stepExhausted world
          else if !jump a then _ else _)
        by_cases target : (!jump a) = true
        · simp only [target, ite_true]
          exact guarded _ _ _ (by simp [stepFailed])
        simp only [ite_eq_right target]
        exact fixed world world {live with pc := a.toNat, stack := rest} info.base
      · subst opcode
        change Stable world (fun gas => if gas < info.base then stepExhausted world
          else if b == 0 then _ else if !jump a then _ else _)
        by_cases zero : (b == 0) = true
        · simp only [zero, ite_true]
          exact fixedNext world world live rest info.base
        simp only [ite_eq_right zero]
        by_cases target : (!jump a) = true
        · simp only [target, ite_true]
          exact guarded _ _ _ (by simp [stepFailed])
        simp only [ite_eq_right target]
        exact fixed world world {live with pc := a.toNat, stack := rest} info.base
      · subst opcode
        exact fixedNext world world live rest info.base
      · subst opcode
        exact fixedNext world world live (0 :: rest) info.base
      · subst opcode
        change Stable world (fun gas => if env.isStatic then stepFailed world else _)
        by_cases static : env.isStatic = true
        · simp only [static, ite_true]
          exact noNext _ _ (by simp [stepFailed])
        simp only [ite_eq_right static]
        let log := World.Log.mk env.address ((stack.take info.inputs).drop 2)
        exact memoryNext world
          (fun grown => {world with logs := world.logs ++ [log (readBytes grown a.toNat b.toNat)]})
          live (info.base + info.dynamic*b.toNat) a.toNat b.toNat
          (fun grown => {live with pc := pc+1, stack := rest, memory := grown})

/-- A paid physical step determines its exact debit at every starting balance. -/
theorem metered_step (cfg : Config) (world nextWorld : Journal) (before after : Frame)
    (fork : cfg.fork = .cancun)
    (allowed : admitted (before.code[before.pc]?.getD 0).toNat = true)
    (paid : instruction cfg world before = .ok (.next nextWorld after)) :
    ∀ balance, instruction cfg world {before with gas := balance} =
      if balance < before.gas-after.gas then stepExhausted world
      else .ok (.next nextWorld {after with gas := balance-(before.gas-after.gas)}) :=
  instruction_stable cfg world before before.code.length (before.code[before.pc]?.getD 0)
    (pushValue before.code before.pc) (validJump before.code) fork allowed
      before.gas nextWorld after paid

end SolarTV.EVM.State.PrefixPricing
