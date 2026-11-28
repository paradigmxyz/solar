import SolarTV.EVMIR.Transforms.PermitRecovery

/-! Compare discovered root executions through normal EVM settlement.
Each certificate checks the physical interpreter and stays valid with
extra work fuel. The search cannot certify a model error. -/

namespace SolarTV.EVM.RootRefinement
open EvmRules SolarTV.Execution State FlashEntry

structure Closed (cfg : Config) (world : Journal) (frame : Frame) (gas : Nat) where
  work : Nat
  result : Result
  checked : ∀ fuel, ∃ actual, run (fuel+work) cfg world {frame with gas} = .ok actual ∧
    actual.stop = result.stop ∧ actual.data = result.data ∧ actual.gas = result.gas ∧
    (actual.stop = .success → actual.world = result.world)

namespace Closed

def exhausted {cfg world frame gas} (work : Nat)
    (checked : ∀ fuel, OutOfGas (run (fuel+work) cfg world {frame with gas})) :
    Closed cfg world frame gas where
  work := work
  result := ⟨.outOfGas,[],world,0,0⟩
  checked fuel := by
    obtain ⟨actual, ran, stop, data, remaining⟩ := checked fuel
    exact ⟨actual,ran,stop,data,remaining,by simp [stop]⟩

def halt {cfg world frame gas} (result : Result)
    (action : instruction cfg world {frame with gas} = .ok (.done result)) :
    Closed cfg world frame gas :=
  ⟨1,result,fun fuel => ⟨_,run_done fuel action,rfl,rfl,rfl,fun _ => rfl⟩⟩

def prepend {cfg world frame finalWorld finalFrame gas work debit}
    (trace : Segment cfg world frame finalWorld finalFrame gas work debit)
    (tail : Closed cfg finalWorld finalFrame (gas-debit)) : Closed cfg world frame gas :=
  if short : gas < debit then exhausted (tail.work+work) (fun fuel => by
    rw [← Nat.add_assoc]
    exact trace.unpaid short _)
  else
    ⟨tail.work+work,tail.result,fun fuel => by
      obtain ⟨r, eq, stop, data, remaining, journal⟩ := tail.checked fuel
      rw [← Nat.add_assoc, trace.paid (by omega), eq]
      exact ⟨_,rfl,stop,data,remaining,journal⟩⟩

def resume {cfg world frame finalWorld finalFrame gas work debit}
    (trace : Segment cfg world frame finalWorld finalFrame gas work debit)
    (tail : Unit → Option (Closed cfg finalWorld finalFrame (gas-debit))) :
    Option (Closed cfg world frame gas) :=
  if short : gas < debit then some (exhausted work (trace.unpaid short))
  else (tail ()).map (prepend trace)

def recoveryShort {cfg world frame gas}
    (site : PermitRecovery.Site cfg world frame)
    (bad : MeteredSample.Prefix cfg (warmAddress world 1) site.failed)
    (debit : 47 < bad.debit) (word : gas < 2^256) (short : gas < 2+site.fee+3047) :
    Closed cfg world frame gas :=
  exhausted (bad.work+2) (fun fuel => by
    rw [← Nat.add_assoc]
    exact PermitRecovery.unpaid site bad.checked debit fuel gas word short)

def recoveryPaid {cfg world frame gas}
    (site : PermitRecovery.Site cfg world frame)
    (word : gas < 2^256) (paid : 2+site.fee+3047 ≤ gas)
    (tail : Closed cfg (warmAddress world 1) site.returned (gas-(2+site.fee+3000))) :
    Closed cfg world frame gas :=
  ⟨tail.work+2,tail.result,fun fuel => by
    obtain ⟨r, eq, stop, data, remaining, journal⟩ := tail.checked fuel
    rw [← Nat.add_assoc, (PermitRecovery.funded site).run _ _ paid word, eq]
    exact ⟨_,rfl,stop,data,remaining,journal⟩⟩

/-- Ignore work fuel and apply the same root settlement as the interpreter. -/
theorem settles {cfg world frame gas} (certificate : Closed cfg world frame gas) (fuel : Nat) :
    (State.execute (fuel+certificate.work) cfg world {frame with gas}).map
      (fun result => {result with work := 0}) =
      .ok (BudgetedPath.settle world certificate.result) := by
  obtain ⟨actual, ran, stop, data, remaining, journal⟩ := certificate.checked fuel
  unfold State.execute BudgetedPath.settle
  rw [ran]
  simp only [Bind.bind, Except.bind, Pure.pure, Except.pure, stop, data, remaining]
  by_cases success : certificate.result.stop = .success
  · simp [success, journal (stop.trans success), Except.map]
  · simp [success, Except.map]

end Closed

/-- The comparison uses committed effects and refunds and rejects failed
model executions. Both schedules may use different amounts of work fuel. -/
theorem refines {cfg₁ cfg₂ world₁ world₂ f₁ f₂ gas}
    (before : Closed cfg₁ world₁ f₁ gas) (after : Closed cfg₂ world₂ f₂ gas)
    (related : equivalent cfg₁ cfg₂ .refine
      (.ok (BudgetedPath.settle world₁ before.result))
      (.ok (BudgetedPath.settle world₂ after.result))) (fuel₁ fuel₂ : Nat) :
    equivalent cfg₁ cfg₂ .refine (State.execute (fuel₁+before.work) cfg₁ world₁ {f₁ with gas})
      (State.execute (fuel₂+after.work) cfg₂ world₂ {f₂ with gas}) := by
  have old := before.settles fuel₁
  have new := after.settles fuel₂
  cases run₁ : State.execute (fuel₁+before.work) cfg₁ world₁ {f₁ with gas}
  · rw [run₁] at old
    cases old
  case ok a =>
    cases run₂ : State.execute (fuel₂+after.work) cfg₂ world₂ {f₂ with gas}
    · rw [run₂] at new
      cases new
    case ok b =>
      rw [run₁] at old
      rw [run₂] at new
      simp only [Except.map, Except.ok.injEq] at old new
      rw [← old, ← new] at related
      exact related

/-- A RETURN or REVERT whose memory expansion was already paid along the route. -/
theorem outputReady (cfg : Config) (world : Journal) (frame : Frame)
    (offset size : Word) (tail : Stack) (revert : Bool)
    (code : frame.code[frame.pc]? = some (if revert then 0xfd else 0xf3))
    (schema : available cfg (if revert then 0xfd else 0xf3) = ⟨true,0,0,2,0⟩)
    (stack : frame.stack = offset :: size :: tail) (room : tail.length ≤ 1024)
    (memory : expand frame.memory offset.toNat size.toNat = .ok frame.memory) (gas : Nat) :
    instruction cfg world {frame with gas} =
      .ok (.done ⟨if revert then .reverted else .success,
        readBytes frame.memory offset.toNat size.toNat,world,gas,0⟩) := by
  have inside := (List.getElem?_eq_some_iff.mp code).1
  have cost := MIR.CallDebit.memoryCharge_zero _ _ _ memory
  cases revert <;> simp_all [instruction, instructionWithImage, Nat.not_le_of_gt inside,
    pureOp, withMemory, Bind.bind, Except.bind] <;> omega

theorem revertReady (cfg : Config) (world : Journal) (frame : Frame) (offset size : Word) (tail : Stack)
    (code : frame.code[frame.pc]? = some 0xfd) (schema : available cfg 0xfd = ⟨true,0,0,2,0⟩)
    (stack : frame.stack = offset :: size :: tail) (room : tail.length ≤ 1024)
    (memory : expand frame.memory offset.toNat size.toNat = .ok frame.memory) (gas : Nat) :
    instruction cfg world {frame with gas} =
      .ok (.done ⟨.reverted,readBytes frame.memory offset.toNat size.toNat,world,gas,0⟩) :=
  outputReady cfg world frame offset size tail true code schema stack room memory gas

/-- When a guard takes the same revert with a smaller debit, it refines
the original for every balance, including both admission thresholds. -/
theorem revertRefines {cfg₁ cfg₂ world₁ world₂ f₁ f₂ j₁ j₂ z₁ z₂ work₁ work₂ debit₁ debit₂}
    (old : MeteredPrefix cfg₁ world₁ f₁ j₁ z₁ work₁ debit₁)
    (new : MeteredPrefix cfg₂ world₂ f₂ j₂ z₂ work₂ debit₂)
    (data : List Byte) (lower : debit₂ ≤ debit₁)
    (halt₁ : ∀ gas, instruction cfg₁ j₁ {z₁ with gas} = .ok (.done ⟨.reverted,data,j₁,gas,0⟩))
    (halt₂ : ∀ gas, instruction cfg₂ j₂ {z₂ with gas} = .ok (.done ⟨.reverted,data,j₂,gas,0⟩))
    (same : observe cfg₁ .exact ⟨.reverted,data,world₁,0,0⟩ =
      observe cfg₂ .exact ⟨.reverted,data,world₂,0,0⟩)
    (fuel₁ fuel₂ gas : Nat) :
    equivalent cfg₁ cfg₂ .refine (State.execute (fuel₁+1+work₁) cfg₁ world₁ {f₁ with gas})
      (State.execute (fuel₂+1+work₂) cfg₂ world₂ {f₂ with gas}) := by
  let first := Closed.prepend (Segment.metered (gas := gas) old) (Closed.halt _ (halt₁ (gas-debit₁)))
  let last := Closed.prepend (Segment.metered (gas := gas) new) (Closed.halt _ (halt₂ (gas-debit₂)))
  have works₁ : first.work = 1+work₁ := by
    by_cases h : gas < debit₁ <;> simp [first, Closed.prepend, h, Closed.halt, Closed.exhausted]
  have works₂ : last.work = 1+work₂ := by
    by_cases h : gas < debit₂ <;> simp [last, Closed.prepend, h, Closed.halt, Closed.exhausted]
  rw [Nat.add_assoc, Nat.add_assoc, ← works₁, ← works₂]
  apply refines first last _ fuel₁ fuel₂
  by_cases short : gas < debit₁
  · simp [first, Closed.prepend, short, Closed.exhausted, BudgetedPath.settle, equivalent]
  · have paid : ¬gas < debit₂ := by omega
    simp only [first, last, Closed.prepend, dite_eq_right short, dite_eq_right paid, Closed.halt]
    change Stop.reverted = .outOfGas ∨
      (observe cfg₁ .effects ⟨.reverted,data,world₁,0,0⟩ =
        observe cfg₂ .effects ⟨.reverted,data,world₂,0,0⟩ ∧
        world₁.refund = world₂.refund ∧ gas-debit₁ ≤ gas-debit₂)
    exact Or.inr ⟨congrArg (fun r : Observation => {r with gas := 0, refund := 0}) same,
      congrArg Observation.refund same, by omega⟩

end SolarTV.EVM.RootRefinement
