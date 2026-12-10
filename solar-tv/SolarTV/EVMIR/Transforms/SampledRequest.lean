import SolarTV.EVMIR.State.ControlFlow
import SolarTV.EVMIR.State.MeteredPrefix
import SolarTV.EVMIR.Transforms.CallBudgetProfile

/-! A local bytecode proof for a GAS word carried to a later CALL. The
projection follows only fallthrough edges. Its stack facts apply to every
concrete execution following those edges, at any gas budget. -/

namespace SolarTV.EVM.SampledRequest
open EvmRules SolarTV.Execution State

/-- The concrete interpreter must take every edge in order. An exceptional
halt or a taken branch to another PC does not have this trace. -/
inductive Fallthrough (cfg : Config) (code : CodeChunks) :
    Nat → Journal → Frame → Journal → Frame → Prop where
  | done (world : Journal) (frame : Frame) : Fallthrough cfg code 0 world frame world frame
  | step {count world nextWorld endWorld before after last byte}
      (image : before.code = code.bytes)
      (fetched : code.get? before.pc = some byte)
      (execution : instruction cfg world before = .ok (.next nextWorld after))
      (edge : after.pc = before.pc+1+pushWidth byte.toNat)
      (rest : Fallthrough cfg code count nextWorld after endWorld last) :
      Fallthrough cfg code (count+1) world before endWorld last

/-- Work backwards from a desired slot at the end of the fallthrough path.
Only stack positions are evaluated. The sample word remains symbolic. -/
def project (cfg : Config) (code : CodeChunks) :
    Nat → Nat → Nat → Option (Nat × Nat)
  | 0, pc, depth => some (pc,depth)
  | count+1, pc, depth =>
    match code.get? pc with
    | none => none
    | some byte =>
      match project cfg code count (pc+1+pushWidth byte.toNat) depth with
      | none => none
      | some (last,afterDepth) =>
        ((stackMotion cfg pc byte.toNat (code.immediate pc)).source afterDepth).map
          (fun beforeDepth => (last,beforeDepth))

theorem project_sound (cfg : Config) (code : CodeChunks)
    {count : Nat} {world endWorld : Journal} {before last : Frame}
    (trace : Fallthrough cfg code count world before endWorld last)
    (depth origin destination : Nat)
    (checked : project cfg code count before.pc depth = some (destination,origin)) :
    last.pc = destination ∧ last.stack[depth]? = before.stack[origin]? ∧
      last.code = before.code ∧ last.gas ≤ before.gas := by
  induction trace generalizing depth origin destination with
  | done =>
    cases checked
    exact ⟨rfl,rfl,rfl,Nat.le_refl _⟩
  | @step count world nextWorld endWorld before after last byte image fetched execution edge _ ih =>
    have decoded : instructionWithImage cfg world before code.size byte
        (code.immediate before.pc) (fun target => (code.jumps 0).contains target.toNat) =
        .ok (.next nextWorld after) := by
      have withCode : ({before with code := code.bytes} : Frame) = before := by
        cases before
        simp_all
      simpa only [withCode, fetched, Option.getD_some] using
        (code.instruction_eq cfg world before).symm.trans (by simpa only [withCode] using execution)
    have effect := instruction_control cfg world before code.size byte (code.immediate before.pc)
      (fun target => (code.jumps 0).contains target.toNat) (.next nextWorld after) after decoded rfl
    let motion := stackMotion cfg before.pc byte.toNat (code.immediate before.pc)
    change project cfg code (count+1) before.pc depth = _ at checked
    simp only [project, fetched, ← edge] at checked
    cases projected : project cfg code count after.pc depth with
    | none => simp [projected] at checked
    | some outcome =>
      obtain ⟨lastPc, afterDepth⟩ := outcome
      rw [projected] at checked
      change (motion.source afterDepth).map (fun slot => (lastPc,slot)) =
        some (destination, origin) at checked
      cases source : motion.source afterDepth with
      | none => simp [source] at checked
      | some beforeDepth =>
        simp only [source, Option.map_some, Option.some.injEq, Prod.mk.injEq] at checked
        obtain ⟨pc, stack, codeEq, gas⟩ := ih depth afterDepth lastPc projected
        obtain ⟨same, paid, _⟩ := effect.2.2
        exact ⟨pc.trans checked.1,
          stack.trans (motion.source_sound _ _ _ _ (effect.2.1 _ rfl) (checked.2 ▸ source)),
          codeEq.trans same, Nat.le_trans gas paid⟩

/-- Start from the real GAS step. If the physical path then reaches the
call, its top word is exactly the earlier sample, even if subsequent
memory expansion and account access changed the remaining gas. -/
theorem reaches (cfg : Config) (code : CodeChunks) (count destination : Nat)
    (world sampledWorld endWorld : Journal) (before sampled last : Frame)
    (image : before.code = code.bytes)
    (opcode : code.get? before.pc = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (space : before.stack.length < 1024)
    (executed : instruction cfg world before = .ok (.next sampledWorld sampled))
    (trace : Fallthrough cfg code count sampledWorld sampled endWorld last)
    (checked : project cfg code count (before.pc+1) 0 = some (destination,0)) :
    last.pc = destination ∧ last.stack[0]? = some (BitVec.ofNat 256 (before.gas-2)) ∧
      last.code = code.bytes ∧ last.gas ≤ before.gas-2 := by
  have found : before.code[before.pc]? = some 0x5a := by
    rw [image, ← CodeChunks.get_eq]
    exact opcode
  have sampling := MessageBoundary.sample cfg world before found schema space
  rw [executed] at sampling
  by_cases short : before.gas < 2
  · simp [short, stepExhausted] at sampling
  simp only [short, ite_false, Except.ok.injEq, Step.next.injEq] at sampling
  obtain ⟨rfl,rfl⟩ := sampling
  obtain ⟨pc, stack, same, gas⟩ := project_sound cfg code trace 0 0 destination checked
  exact ⟨pc,stack,same.trans image,gas⟩

/-- The earlier request covers the entire EIP-150 cap despite any intervening
debits and the memory and access charges at CALL. -/
theorem forwarded_cap (balance atCall debit : Nat)
    (word : balance < 2^256) (remaining : atCall ≤ balance-2) :
    min (BitVec.ofNat 256 (balance-2)).toNat (FundedCallWindow.cap (atCall-debit)) =
      FundedCallWindow.cap (atCall-debit) := by
  rw [BitVec.toNat_ofNat, Nat.mod_eq_of_lt (by omega), Nat.min_eq_right]
  exact Nat.le_trans (Nat.sub_le ..) (Nat.le_trans (Nat.sub_le ..) remaining)

/-- Consume the word at the reached CALL with the existing exact budget
profile. The other operands and the child's contract belong to its placement. -/
theorem call_after_sample {cfg : Config} {world : Journal} {last : Frame}
    {site : FundedCallWindow.Operands} {kind : FundedCallWindow.Kind}
    {child : ChildExecutor}
    (place : FundedCallWindow.Placement cfg world last site kind)
    (policy : CallBudgetProfile.ChildContract place child)
    (cut : CallBudgetProfile.PhysicalCall kind) (request sampled : Word)
    (image : last.code = cut.image) (pc : last.pc = cut.pc)
    (shape : last.stack = request :: site.stack kind)
    (carries : last.stack[0]? = some sampled) :
    CallBudgetProfile.call cfg child world last =
      .ok (CallBudgetProfile.outcome place cut sampled last.gas policy.debit policy.reply) := by
  have sampleEq : request = sampled := by simpa only [shape, List.getElem?_cons_zero,
    Option.some.injEq] using carries
  have frame : cut.frame last site sampled last.gas = last := by
    cases last
    simp_all [CallBudgetProfile.PhysicalCall.frame]
  simpa only [frame] using CallBudgetProfile.call_exact place policy cut sampled last.gas

end SolarTV.EVM.SampledRequest
