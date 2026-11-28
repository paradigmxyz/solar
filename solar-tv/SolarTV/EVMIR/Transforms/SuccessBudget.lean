import SolarTV.EVMIR.Transforms.RootRefinement

/-! Gas-independent admission and debit for a successful root route.
The same certificate covers every incoming balance, including exhaustion
inside an earlier call or at a storage sentry. -/

namespace SolarTV.EVM.SuccessBudget
open EvmRules SolarTV.Execution State FlashEntry RootRefinement

/-- A path pays its debit once admitted. Below admission it exhausts, with
the normal root interpreter responsible for discarding the journal. -/
structure Path (cfg : Config) (world : Journal) (frame : Frame)
    (nextWorld : Journal) (next : Frame) (work spare minimum debit : Nat) : Prop where
  funded : FundedTrace cfg world frame nextWorld next work minimum debit
  short : ∀ fuel gas, gas < minimum → gas < 2^256 →
    OutOfGas (run (fuel+work+spare) cfg world {frame with gas})

namespace Path

theorem metered {cfg w f j z work debit} (path : MeteredPrefix cfg w f j z work debit) :
    Path cfg w f j z work 0 debit debit :=
  ⟨FundedTrace.metered path,fun fuel gas short _ => by simpa using (Segment.metered path).unpaid short fuel⟩

theorem exactDebit {cfg w f j z work debit}
    (path : ∀ gas, gas < 2^256 → Segment cfg w f j z gas work debit) :
    Path cfg w f j z work 0 debit debit := by
  refine ⟨⟨Nat.le_refl _,fun fuel gas paid word => (path gas word).paid paid fuel⟩,?_⟩
  intro fuel gas short word
  simpa using (path gas word).unpaid short fuel

theorem recoverAfter {cfg world frame steps} (site : PermitRecovery.Site cfg world frame)
    (failed : ∀ fuel balance, balance ≤ 47 →
      OutOfGas (run (fuel+steps) cfg (warmAddress world 1) {site.failed with gas := balance})) :
    Path cfg world frame (warmAddress world 1) site.returned 2 steps
      (2+site.fee+3047) (2+site.fee+3000) := by
  refine ⟨PermitRecovery.funded site,?_⟩
  intro fuel gas short word
  rw [show fuel+2+steps = fuel+steps+2 by omega]
  exact PermitRecovery.unpaidAfter site failed fuel gas word short

theorem recover {cfg world frame} (site : PermitRecovery.Site cfg world frame)
    (failed : MeteredSample.Prefix cfg (warmAddress world 1) site.failed)
    (enough : 47 < failed.debit) :
    Path cfg world frame (warmAddress world 1) site.returned 2 failed.work
      (2+site.fee+3047) (2+site.fee+3000) :=
  recoverAfter site fun fuel balance short => (Segment.metered failed.checked).unpaid (by omega) fuel

theorem store {cfg world frame code} (site : PermitRecovery.Store cfg world frame code) :
    let cost := (ERC20Layout.storePrice cfg world frame.environment.address site.slot site.value).gas
    Path cfg world frame site.journalAfter site.frameAfter 1 0 (max 2301 cost) cost := by
  dsimp only
  let cost := (ERC20Layout.storePrice cfg world frame.environment.address site.slot site.value).gas
  refine ⟨⟨Nat.le_max_right ..,?_⟩,?_⟩
  · intro fuel gas paid _
    have debit : site.debit gas = cost := ite_eq_right (Nat.not_lt.mpr paid)
    simpa only [debit] using (site.segment gas).paid (by rw [debit]; omega) fuel
  · intro fuel gas short _
    have debit : site.debit gas = max 2301 cost := ite_eq_left short
    simpa using (site.segment gas).unpaid (by rwa [debit]) fuel

theorem append {cfg w f j z k y work nextWork spare nextSpare minimum nextMinimum debit nextDebit}
    (head : Path cfg w f j z work spare minimum debit)
    (tail : Path cfg j z k y nextWork nextSpare nextMinimum nextDebit) :
    Path cfg w f k y (work+nextWork) (spare+nextSpare)
      (max minimum (debit+nextMinimum)) (debit+nextDebit) := by
  refine ⟨head.funded.append tail.funded,?_⟩
  intro fuel gas short word
  by_cases first : gas < minimum
  · rw [show fuel+(work+nextWork)+(spare+nextSpare) = (fuel+nextWork+nextSpare)+work+spare by omega]
    exact head.short _ gas first word
  · rw [show fuel+(work+nextWork)+(spare+nextSpare) = (fuel+spare+nextWork+nextSpare)+work by omega,
      head.funded.run _ gas (by omega) word]
    have cost := head.funded.affordable
    obtain ⟨r,ran,stop,data,left⟩ := tail.short (fuel+spare) (gas-debit) (by omega) (by omega)
    rw [ran]
    exact ⟨_,rfl,stop,data,left⟩

theorem appendExact {cfg w f j z k y work nextWork spare nextSpare debit nextDebit}
    (head : Path cfg w f j z work spare debit debit)
    (tail : Path cfg j z k y nextWork nextSpare nextDebit nextDebit) :
    Path cfg w f k y (work+nextWork) (spare+nextSpare) (debit+nextDebit) (debit+nextDebit) := by
  simpa only [Nat.max_eq_right (Nat.le_add_right debit nextDebit)] using head.append tail

/-- Attach a tail which carries the GAS result in its starting stack.
The tail proof gives a uniform charge and final state for all sample words. -/
theorem afterSample {cfg w f j z work spare minimum debit} (probe : Nat)
    (opcode : f.code[f.pc]? = some 0x5a) (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (room : f.stack.length < 1024)
    (tail : ∀ word : Word,
      Path cfg w {f with pc := f.pc+1, stack := word :: f.stack, gas := probe} j z work spare minimum debit) :
    Path cfg w f j z (work+1) spare (2+minimum) (2+debit) := by
  refine ⟨⟨by have := (tail 0).funded.affordable; omega,?_⟩,?_⟩
  · intro fuel gas paid word
    have sample := Segment.sample cfg w f gas probe opcode schema room
    have following := (tail (BitVec.ofNat 256 (gas-2))).funded
    rw [show fuel+(work+1) = fuel+work+1 by omega, sample.paid (by omega)]
    change ((run (fuel+work) cfg w
      {f with pc := f.pc+1, stack := BitVec.ofNat 256 (gas-2) :: f.stack, gas := gas-2}).map _) = _
    rw [following.run fuel (gas-2) (by omega) (by omega), Nat.sub_sub]
    cases run fuel cfg j {z with gas := gas-(2+debit)} <;> simp [Except.map, Nat.add_assoc]
  · intro fuel gas short word
    have sample := Segment.sample cfg w f gas probe opcode schema room
    rw [show fuel+(work+1)+spare = (fuel+work+spare)+1 by omega]
    by_cases before : gas < 2
    · exact sample.unpaid before _
    · rw [sample.paid (by omega)]
      obtain ⟨r,ran,stop,data,remaining⟩ :=
        (tail (BitVec.ofNat 256 (gas-2))).short fuel (gas-2) (by omega) (by omega)
      change OutOfGas ((run (fuel+work+spare) cfg w
        {f with pc := f.pc+1, stack := BitVec.ofNat 256 (gas-2) :: f.stack, gas := gas-2}).map _)
      rw [ran]
      exact ⟨_,rfl,stop,data,remaining⟩

end Path

structure Exit (cfg : Config) (world : Journal) (frame : Frame) where
  lastWorld : Journal
  last : Frame
  work : Nat
  spare : Nat
  minimum : Nat
  debit : Nat
  path : Path cfg world frame lastWorld last work spare minimum debit
  halt : ∀ gas, instruction cfg lastWorld {last with gas} =
    .ok (.done ⟨.success,[],lastWorld,gas,0⟩)

namespace Exit

def prepend {cfg w f j z work spare minimum debit}
    (path : Path cfg w f j z work spare minimum debit) (tail : Exit cfg j z) :
    Exit cfg w f where
  lastWorld := tail.lastWorld
  last := tail.last
  work := work+tail.work
  spare := spare+tail.spare
  minimum := max minimum (debit+tail.minimum)
  debit := debit+tail.debit
  path := path.append tail.path
  halt := tail.halt

def closed {cfg world frame} (exit : Exit cfg world frame) (gas : Nat) (word : gas < 2^256) :
    Closed cfg world frame gas :=
  if short : gas < exit.minimum then
    Closed.exhausted (1+exit.work+exit.spare) (fun fuel => by
      rw [← Nat.add_assoc, ← Nat.add_assoc]
      exact exit.path.short (fuel+1) gas short word)
  else
    ⟨1+exit.work+exit.spare,⟨.success,[],exit.lastWorld,gas-exit.debit,0⟩,fun fuel => by
      rw [show fuel+(1+exit.work+exit.spare) = (fuel+exit.spare)+1+exit.work by omega,
        exit.path.funded.exit ⟨.success,[],exit.lastWorld,0,0⟩ exit.halt
          (fuel+exit.spare) gas (by omega) word]
      exact ⟨_,rfl,rfl,rfl,rfl,fun _ => rfl⟩⟩

theorem work_closed {cfg world frame} (exit : Exit cfg world frame) (gas : Nat) (word : gas < 2^256) :
    (exit.closed gas word).work = 1+exit.work+exit.spare := by
  by_cases short : gas < exit.minimum <;> simp [closed, short, Closed.exhausted]

/-- Compare successful-route schedules at every EVM-word balance.
The exact exit agreement includes storage, logs and signed refunds. -/
theorem refines {cfg₁ cfg₂ w₁ w₂ f₁ f₂}
    (old : Exit cfg₁ w₁ f₁) (new : Exit cfg₂ w₂ f₂)
    (earlier : new.minimum ≤ old.minimum) (cheaper : new.debit ≤ old.debit)
    (same : observe cfg₁ .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
      observe cfg₂ .exact ⟨.success,[],finalize new.lastWorld,0,0⟩)
    (fuel₁ fuel₂ gas : Nat) (word : gas < 2^256) :
    equivalent cfg₁ cfg₂ .refine
      (State.execute (fuel₁+(1+old.work+old.spare)) cfg₁ w₁ {f₁ with gas})
      (State.execute (fuel₂+(1+new.work+new.spare)) cfg₂ w₂ {f₂ with gas}) := by
  rw [← old.work_closed gas word, ← new.work_closed gas word]
  apply RootRefinement.refines (old.closed gas word) (new.closed gas word) _ fuel₁ fuel₂
  by_cases short : gas < old.minimum
  · simp [closed, short, Closed.exhausted, equivalent, BudgetedPath.settle]
  · have paid : ¬ gas < new.minimum := by omega
    simp only [closed, dite_eq_right short, dite_eq_right paid]
    change Stop.success = .outOfGas ∨
      (observe cfg₁ .effects ⟨.success,[],finalize old.lastWorld,0,0⟩ =
        observe cfg₂ .effects ⟨.success,[],finalize new.lastWorld,0,0⟩ ∧
       (finalize old.lastWorld).refund = (finalize new.lastWorld).refund ∧
       gas-old.debit ≤ gas-new.debit)
    exact Or.inr ⟨congrArg (fun r : Observation => {r with gas := 0, refund := 0}) same,
      congrArg Observation.refund same, by omega⟩

end Exit

end SolarTV.EVM.SuccessBudget
