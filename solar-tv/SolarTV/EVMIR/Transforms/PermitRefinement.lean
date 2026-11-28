import SolarTV.EVMIR.Transforms.SuccessBudget

/-! A successful permit performs two stores and emits an approval log.
Storage prices and settled effects agree for arbitrary prestate when both
images use the same operands and the journals differ only in root code. -/

namespace SolarTV.EVM.PermitRefinement
open EvmRules SolarTV.Execution State

private def eraseCode (root : Address) (a : Account) : Account :=
  {a with code := if a.address == root then [] else a.code}

/-- Discard only the running image, consistently in both account lists. -/
def eraseRoot (root : Address) (journal : Journal) : Journal :=
  {journal with
    accounts := journal.accounts.map (eraseCode root)
    original := journal.original.map (eraseCode root)}

private theorem find_erased (root owner : Address) (accounts : List Account) :
    ((accounts.map (eraseCode root)).find? (fun a => a.address == owner)).getD {address := owner} =
      eraseCode root ((accounts.find? (fun a => a.address == owner)).getD {address := owner}) := by
  induction accounts with
  | nil => simp [eraseCode]
  | cons head tail ih =>
    have address : (eraseCode root head).address = head.address := rfl
    simp only [List.map_cons, List.find?_cons, address]
    split
    · rfl
    · exact ih

theorem warmSlot_erased (root owner : Address) (slot : Word) (journal : Journal) :
    eraseRoot root (warmSlot journal owner slot) = warmSlot (eraseRoot root journal) owner slot := rfl

theorem loadPrice_erased (cfg : Config) (owner : Address) (slot : Word) (journal : Journal) :
    ERC20Layout.loadPrice cfg (eraseRoot cfg.root journal) owner slot =
      ERC20Layout.loadPrice cfg journal owner slot := rfl

theorem readSlot_erased (root owner : Address) (key : Word) (journal : Journal) :
    ERC20Layout.readSlot (eraseRoot root journal) owner key =
      ERC20Layout.readSlot journal owner key := by
  simp only [ERC20Layout.readSlot, account, eraseRoot, find_erased, eraseCode]

theorem storePrice_erased (cfg : Config) (owner : Address) (key value : Word) (journal : Journal) :
    ERC20Layout.storePrice cfg (eraseRoot cfg.root journal) owner key value =
      ERC20Layout.storePrice cfg journal owner key value := by
  simp only [ERC20Layout.storePrice, ERC20Layout.readSlot, account, eraseRoot, find_erased, eraseCode]

private theorem filter_erased (root : Address) (keep : Account → Bool)
    (stable : ∀ a, keep (eraseCode root a) = keep a) (accounts : List Account) :
    (accounts.map (eraseCode root)).filter keep = (accounts.filter keep).map (eraseCode root) := by
  induction accounts with
  | nil => rfl
  | cons head tail ih =>
    simp only [List.map_cons, List.filter_cons, stable]
    split <;> simp only [List.map_cons, ih]

theorem storeSlot_erased (cfg : Config) (owner : Address) (key value : Word) (journal : Journal) :
    eraseRoot cfg.root (ERC20Layout.storeSlot cfg journal owner key value) =
      ERC20Layout.storeSlot cfg (eraseRoot cfg.root journal) owner key value := by
  have filtered := filter_erased cfg.root (fun a => a.address != (account journal owner).address)
    (fun _ => rfl) journal.accounts
  have cost := storePrice_erased cfg owner key value journal
  unfold eraseRoot at cost
  simp only [ERC20Layout.storeSlot, account, warmSlot, putAccount, eraseRoot,
    find_erased, List.map_cons, cost]
  unfold account at filtered
  simp only [eraseCode, filtered]
  rfl

private theorem observe_erased (cfg : Config) (journal : Journal) (stop : Stop) (data : List Byte) :
    observe cfg .exact ⟨stop,data,eraseRoot cfg.root journal,0,0⟩ =
      observe cfg .exact ⟨stop,data,journal,0,0⟩ := by
  simp only [observe, eraseRoot, List.map_map, Function.comp_def]
  congr 3
  funext a
  by_cases same : a.address = cfg.root <;> simp [eraseCode, same]

private theorem finalize_erased (root : Address) (journal : Journal) :
    eraseRoot root (finalize journal) = finalize (eraseRoot root journal) := by
  have filtered := filter_erased root (fun a => !a.destroyed) (fun _ => rfl) journal.accounts
  simp only [finalize, eraseRoot, filtered]

theorem reverted (cfg : Config) (before after : Journal) (data : List Byte)
    (shared : eraseRoot cfg.root before = eraseRoot cfg.root after) :
    observe cfg .exact ⟨.reverted,data,before,0,0⟩ = observe cfg .exact ⟨.reverted,data,after,0,0⟩ := by
  rw [← observe_erased cfg before, shared, observe_erased]

/-- The nonce and allowance may alias. Applying both writes in the same
order gives equal prices, including signed refunds, at both store sites. -/
theorem prices (cfg : Config) (owner : Address) (nonceKey nonce allowanceKey allowance : Word)
    (before after : Journal) (shared : eraseRoot cfg.root before = eraseRoot cfg.root after) :
    ERC20Layout.storePrice cfg before owner nonceKey nonce =
      ERC20Layout.storePrice cfg after owner nonceKey nonce ∧
    ERC20Layout.storePrice cfg (ERC20Layout.storeSlot cfg before owner nonceKey nonce)
        owner allowanceKey allowance =
      ERC20Layout.storePrice cfg (ERC20Layout.storeSlot cfg after owner nonceKey nonce)
        owner allowanceKey allowance := by
  have same : eraseRoot cfg.root (ERC20Layout.storeSlot cfg before owner nonceKey nonce) =
      eraseRoot cfg.root (ERC20Layout.storeSlot cfg after owner nonceKey nonce) := by
    simp only [storeSlot_erased, shared]
  constructor
  · rw [← storePrice_erased cfg owner nonceKey nonce before, shared, storePrice_erased]
  · rw [← storePrice_erased cfg owner allowanceKey allowance, same, storePrice_erased]

/-- Relate the settled result after a shared recovery access, nonce write,
allowance write and approval log. This includes arbitrary original and
current storage, warmth, existing logs and initial refund. -/
theorem settled (cfg : Config) (owner : Address) (nonceKey nonce allowanceKey allowance : Word)
    (topics : List Word) (data : List Byte) (before after : Journal)
    (shared : eraseRoot cfg.root before = eraseRoot cfg.root after) :
    let commit (journal : Journal) :=
      let warmed := warmAddress journal 1
      let incremented := ERC20Layout.storeSlot cfg warmed owner nonceKey nonce
      let allowed := ERC20Layout.storeSlot cfg incremented owner allowanceKey allowance
      ERC20Layout.log allowed owner topics data
    observe cfg .exact ⟨.success,[],finalize (commit before),0,0⟩ =
      observe cfg .exact ⟨.success,[],finalize (commit after),0,0⟩ := by
  dsimp only
  apply Eq.trans (observe_erased cfg _ .success []).symm
  apply Eq.trans _ (observe_erased cfg _ .success [])
  simp only [finalize_erased]
  have log_erased (journal : Journal) :
      eraseRoot cfg.root (ERC20Layout.log journal owner topics data) =
        ERC20Layout.log (eraseRoot cfg.root journal) owner topics data := rfl
  have warm_erased (journal : Journal) :
      eraseRoot cfg.root (warmAddress journal 1) = warmAddress (eraseRoot cfg.root journal) 1 := rfl
  simp only [log_erased, storeSlot_erased, warm_erased, shared]

/-- Cumulative ordinary-instruction debit at each effect boundary and
at STOP. Recovery and the store quotes are added separately. -/
structure Overheads where
  recovery : Nat
  nonce : Nat
  allowance : Nat
  stop : Nat

def Overheads.debit (overheads : Overheads) (recovery nonce allowance : Nat) : Nat :=
  overheads.stop + recovery + nonce + allowance

def Overheads.minimum (overheads : Overheads) (recovery nonce allowance : Nat) : Nat :=
  max (overheads.recovery + recovery + 47)
    (max (overheads.nonce + recovery + max 2301 nonce)
      (max (overheads.allowance + recovery + nonce + max 2301 allowance)
        (overheads.debit recovery nonce allowance)))

/-- When the cumulative ordinary charge falls at each effect boundary,
the admission and debit improve for every common recovery and store
price, including the separate SSTORE sentries. -/
theorem bounds (before after : Overheads)
    (recovery : after.recovery ≤ before.recovery) (nonce : after.nonce ≤ before.nonce)
    (allowance : after.allowance ≤ before.allowance) (stop : after.stop ≤ before.stop)
    (fee noncePrice allowancePrice : Nat) :
    after.minimum fee noncePrice allowancePrice ≤ before.minimum fee noncePrice allowancePrice ∧
    after.debit fee noncePrice allowancePrice ≤ before.debit fee noncePrice allowancePrice := by
  unfold Overheads.minimum Overheads.debit
  omega

/-- The metered physical path has exactly the admission and net debit
predicted by its cumulative ordinary costs and three effect prices. -/
theorem route {cfg j₀ j₁ j₂ j₃ j₄ j₅ j₆ j₇ f₀ f₁ f₂ f₃ f₄ f₅ f₆ f₇
    w₁ w₂ w₃ w₄ w₅ w₆ w₇ spare a b c d fee nonce allowance}
    (entry : SuccessBudget.Path cfg j₀ f₀ j₁ f₁ w₁ 0 a a)
    (recovery : SuccessBudget.Path cfg j₁ f₁ j₂ f₂ w₂ spare (fee+47) fee)
    (toNonce : SuccessBudget.Path cfg j₂ f₂ j₃ f₃ w₃ 0 b b)
    (writeNonce : SuccessBudget.Path cfg j₃ f₃ j₄ f₄ w₄ 0 (max 2301 nonce) nonce)
    (toAllowance : SuccessBudget.Path cfg j₄ f₄ j₅ f₅ w₅ 0 c c)
    (writeAllowance : SuccessBudget.Path cfg j₅ f₅ j₆ f₆ w₆ 0 (max 2301 allowance) allowance)
    (finish : SuccessBudget.Path cfg j₆ f₆ j₇ f₇ w₇ 0 d d) :
    let ordinary : Overheads := ⟨a,a+b,a+b+c,a+b+c+d⟩
    SuccessBudget.Path cfg j₀ f₀ j₇ f₇ (w₁+(w₂+(w₃+(w₄+(w₅+(w₆+w₇)))))) spare
      (ordinary.minimum fee nonce allowance) (ordinary.debit fee nonce allowance) := by
  have path := entry.append (recovery.append (toNonce.append (writeNonce.append
    (toAllowance.append (writeAllowance.append finish)))))
  have admission :
      max a (a + max (fee+47) (fee + max b (b + max (max 2301 nonce)
        (nonce + max c (c + max (max 2301 allowance) (allowance+d)))))) =
      (Overheads.mk a (a+b) (a+b+c) (a+b+c+d)).minimum fee nonce allowance := by
    dsimp only [Overheads.minimum, Overheads.debit]
    omega
  have debit : a+(fee+(b+(nonce+(c+(allowance+d))))) =
      (Overheads.mk a (a+b) (a+b+c) (a+b+c+d)).debit fee nonce allowance := by
    dsimp only [Overheads.debit]
    omega
  rw [admission, debit] at path
  simpa using path

end SolarTV.EVM.PermitRefinement
