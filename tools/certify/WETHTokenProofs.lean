import WETHSymbolic.Statement
import W1Proofs.Tactic

set_option Elab.async false
set_option maxRecDepth 100000

namespace Certified.WETHSymbolic

open SolarTV SolarTV.Machine SolarTV.Milestone.W1 EvmRules

def observed (o : Oracle) (call : Call) : Option Observable :=
  (EVM.Program.run o program call 20).map (fun (h, s) => observe call s h)

/-- The memory after the mint block's stores, in the exact order the IR writes them. -/
def rawLoadMem (o : Oracle) (call : Call) : Mem :=
  (((Mem.initial.store 12 2275545506).store 0 (BitVec.setWidth 256 o.caller)).expand 12 32).store 32
    (BitVec.ofNat 256 call.callvalue)

def rawBalanceSlot (o : Oracle) : Word :=
  o.keccak (((Mem.initial.store 12 2275545506).store 0 (BitVec.setWidth 256 o.caller)).read 12 32)

def rawTopic (o : Oracle) (call : Call) : Word :=
  Evm.shr 96 ((rawLoadMem o call).load 12)

/-- The mint observation as the symbolic execution of `evm11` writes it, before the overlapping
memory reads are related to the caller and balance slot. -/
def rawMintObservation (o : Oracle) (call : Call) : Observable :=
  let amount : Word := BitVec.ofNat 256 call.callvalue
  let st := (State.initial call).storage
  let supply := st totalSupplySlot
  let sum := Evm.add supply amount
  if sum < supply then rejected call (BitVec.ofNat 256 0xe5cfe957) []
  else
    let withSupply := update st totalSupplySlot sum
    let slot := rawBalanceSlot o
    let stored := update withSupply slot (Evm.add (withSupply slot) amount)
    ⟨true, [],
      [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
        0, (rawTopic o call).toNat], payload amount)],
      fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

/-- The memory after a balance store at offset 12 and a word at offset 0. -/
def rawLoadMemFor (dst amount : Word) : Mem :=
  (((Mem.initial.store 12 2275545506).store 0 dst).expand 12 32).store 32 amount

def rawTransferToSlot (o : Oracle) (call : Call) : Word :=
  o.keccak (((Mem.initial.store 12 2275545506).store 0 (calldataWord call 4)).read 12 32)

/-- The transfer observation as the symbolic execution of `evm11` writes it, before memory
stores are related to the caller, destination and balance slot. -/
def rawTransferObservation (o : Oracle) (call : Call) : Observable :=
  let sender : Word := BitVec.setWidth 256 o.caller
  let dst : Word := calldataWord call 4
  let amount : Word := calldataWord call 36
  let st := (State.initial call).storage
  let fromSlot := rawBalanceSlot o
  let fromBalance := st fromSlot
  let toSlot := rawTransferToSlot o call
  if fromBalance < amount then rejected call (BitVec.ofNat 256 0xf4d678b8) []
  else
    let debited := update st fromSlot (Evm.sub fromBalance amount)
    let stored := update debited toSlot (Evm.add (debited toSlot) amount)
    ⟨true, payload 1,
      [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
        sender.toNat, (Evm.shr 96 ((rawLoadMemFor dst amount).load 12)).toNat], payload amount)],
      fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

set_option maxRecDepth 1000000 in
private theorem byte_or_shl_seed_lt20 (caller : Word) (i : Nat) (hi : i < 20) :
    SolarTV.Memory.byte caller (12 + i) =
    SolarTV.Memory.byte (Evm.or (Evm.shl 96 caller) (BitVec.ofNat 256 2275545506)) i := by
  unfold Evm.or Evm.shl SolarTV.Memory.byte
  simp only [show (96 : Word).ult 256 = true from rfl, Bool.cond_true, BitVec.shiftLeft_eq']
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  have hseed : (2275545506 : Nat).testBit (8 * (31 - i) + j) = false := by
    apply Nat.testBit_lt_two_pow
    have h32 : 2275545506 < 2 ^ 32 := by decide
    have hpow : (2 : Nat) ^ 32 ≤ 2 ^ (8 * (31 - i) + j) := Nat.pow_le_pow_right (by decide) (by omega)
    omega
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
    BitVec.getLsbD_shiftLeft, BitVec.getLsbD_ofNat,
    show (96 : Word).toNat = 96 from rfl,
    show ¬(8 * (31 - i) + j < 96) by omega,
    show 8 * (31 - i) + j - 96 = 8 * (19 - i) + j by omega,
    show 8 * (31 - (12 + i)) + j = 8 * (19 - i) + j by omega,
    show 8 * (31 - i) + j < 256 by omega,
    hj, decide_true, Bool.true_and, decide_false, Bool.not_false, Bool.false_and, Bool.false_or,
    Bool.or_false, hseed]

private theorem byte_or_shl_seed_ge20 (caller : Word) (i : Nat) (hi : i < 12) :
    SolarTV.Memory.byte (BitVec.ofNat 256 2275545506) (20 + i) =
    SolarTV.Memory.byte (Evm.or (Evm.shl 96 caller) (BitVec.ofNat 256 2275545506)) (i + 20) := by
  have h20 : 20 + i = i + 20 := by omega
  rw [h20]
  unfold Evm.or Evm.shl SolarTV.Memory.byte
  simp only [show (96 : Word).ult 256 = true from rfl, Bool.cond_true, BitVec.shiftLeft_eq']
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
    BitVec.getLsbD_shiftLeft, BitVec.getLsbD_ofNat,
    show (96 : Word).toNat = 96 from rfl,
    show 8 * (31 - (i + 20)) + j < 96 by omega,
    show 8 * (31 - (i + 20)) + j < 256 by omega,
    hj, decide_true, Bool.true_and, Bool.not_false, Bool.not_true, Bool.false_and,
    Bool.false_or, Bool.true_and]

private theorem byte_or_shl_shr_lt20 (caller amount : Word) (i : Nat) (hi : i < 20) :
    SolarTV.Memory.byte caller (12 + i) =
    SolarTV.Memory.byte (Evm.or (Evm.shl 96 caller) (Evm.shr 160 amount)) i := by
  unfold Evm.or Evm.shl Evm.shr SolarTV.Memory.byte
  simp only [show (96 : Word).ult 256 = true from rfl,
    show (160 : Word).ult 256 = true from rfl, Bool.cond_true, BitVec.shiftLeft_eq',
    BitVec.ushiftRight_eq']
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  have hshamt : (160 : Word).toNat = 160 := rfl
  have hout : amount.getLsbD (160 + (8 * (31 - i) + j)) = false :=
    BitVec.getLsbD_of_ge amount _ (by omega)
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
    BitVec.getLsbD_shiftLeft, BitVec.getLsbD_ofNat, hshamt,
    show (96 : Word).toNat = 96 from rfl,
    show ¬(8 * (31 - i) + j < 96) by omega,
    show 8 * (31 - i) + j - 96 = 8 * (19 - i) + j by omega,
    show 8 * (31 - (12 + i)) + j = 8 * (19 - i) + j by omega,
    show 8 * (31 - i) + j < 256 by omega,
    hj, decide_true, Bool.true_and, decide_false, Bool.not_false, Bool.false_and, Bool.false_or,
    Bool.or_false, hout]

private theorem byte_or_shl_shr_ge20 (caller amount : Word) (i : Nat) (hi : i < 12) :
    SolarTV.Memory.byte amount i =
    SolarTV.Memory.byte (Evm.or (Evm.shl 96 caller) (Evm.shr 160 amount)) (i + 20) := by
  unfold Evm.or Evm.shl Evm.shr SolarTV.Memory.byte
  simp only [show (96 : Word).ult 256 = true from rfl,
    show (160 : Word).ult 256 = true from rfl, Bool.cond_true, BitVec.shiftLeft_eq',
    BitVec.ushiftRight_eq']
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  have hshamt : (160 : Word).toNat = 160 := rfl
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
    BitVec.getLsbD_shiftLeft, hshamt,
    show (96 : Word).toNat = 96 from rfl,
    show 8 * (31 - (i + 20)) + j < 96 by omega,
    show 160 + (8 * (31 - (i + 20)) + j) = 8 * (31 - i) + j by omega,
    show 8 * (31 - (i + 20)) + j < 256 by omega,
    show 8 * (31 - i) + j < 256 by omega,
    hj, decide_true, Bool.true_and, Bool.not_false, Bool.not_true, Bool.false_and,
    Bool.false_or, Bool.true_and]

private theorem rawRead_eq (o : Oracle) :
    (((Mem.initial.store 12 2275545506).store 0 (BitVec.setWidth 256 o.caller)).read 12 32) =
      Mem.wordBytes (Evm.or (Evm.shl 96 (BitVec.setWidth 256 o.caller))
        (BitVec.ofNat 256 2275545506)) := by
  set caller : Word := BitVec.setWidth 256 o.caller with hcaller
  have hsplit := Mem.read_append ((Mem.initial.store 12 2275545506).store 0 caller) 12 20 12
  rw [show (20 + 12 : Nat) = 32 from rfl] at hsplit
  have h1 : (((Mem.initial.store 12 2275545506).store 0 caller).read 12 20) =
      (List.range 20).map (fun i => SolarTV.Memory.byte caller (12 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 0 32 _ 12 20 (by decide) (by decide)]
  have h2 : (((Mem.initial.store 12 2275545506).store 0 caller).read 32 12) =
      ((Mem.initial.store 12 2275545506).read 32 12) := by
    rw [Mem.read_store_disjoint _ 0 caller 32 12 (Or.inr (by decide))]
  have h3 : (Mem.initial.store 12 2275545506).read 32 12 =
      (List.range 12).map (fun i => SolarTV.Memory.byte (BitVec.ofNat 256 2275545506) (20 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 12 32 _ 32 12 (by decide) (by decide)]
    apply List.map_congr_left
    intro i hi
    simp
  rw [hsplit, h1, h2, h3]
  unfold Mem.wordBytes
  rw [show List.range 32 = List.range 20 ++ List.map (· + 20) (List.range 12) from by decide]
  rw [List.map_append]
  congr 1
  · apply List.map_congr_left
    intro i hi
    have hi : i < 20 := List.mem_range.mp hi
    exact byte_or_shl_seed_lt20 caller i hi
  · rw [List.map_map]
    apply List.map_congr_left
    intro i hi
    have hi : i < 12 := List.mem_range.mp hi
    exact byte_or_shl_seed_ge20 caller i hi

private theorem rawLoadRead_eq (o : Oracle) (call : Call) :
    ((rawLoadMem o call).read 12 32) =
      Mem.wordBytes (Evm.or (Evm.shl 96 (BitVec.setWidth 256 o.caller))
        (Evm.shr 160 (BitVec.ofNat 256 call.callvalue))) := by
  set caller : Word := BitVec.setWidth 256 o.caller with hcaller
  set amount : Word := BitVec.ofNat 256 call.callvalue with hamount
  unfold rawLoadMem
  change (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amount).read 12 32) = _
  have hsplit := Mem.read_append ((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amount) 12 20 12
  rw [show (20 + 12 : Nat) = 32 from rfl] at hsplit
  have h1 : (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amount).read 12 20) =
      (List.range 20).map (fun i => SolarTV.Memory.byte caller (12 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_disjoint _ 32 32 _ 12 20 (Or.inl (by decide))]
    rw [Mem.read_expand]
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 0 32 _ 12 20 (by decide) (by decide)]
  have h2 : (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amount).read 32 12) =
      (List.range 12).map (fun i => SolarTV.Memory.byte amount i) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 32 32 _ 32 12 (by decide) (by decide)]
    apply List.map_congr_left
    intro i hi
    simp
  rw [hsplit, h1, h2]
  unfold Mem.wordBytes
  rw [show List.range 32 = List.range 20 ++ List.map (· + 20) (List.range 12) from by decide]
  rw [List.map_append]
  congr 1
  · apply List.map_congr_left
    intro i hi
    have hi : i < 20 := List.mem_range.mp hi
    exact byte_or_shl_shr_lt20 caller amount i hi
  · rw [List.map_map]
    apply List.map_congr_left
    intro i hi
    have hi : i < 12 := List.mem_range.mp hi
    exact byte_or_shl_shr_ge20 caller amount i hi

private theorem setWidth_getLsbD_ge (o : Oracle) (j : Nat) (hj : 160 ≤ j) :
    (BitVec.setWidth 256 o.caller).getLsbD j = false := by
  rw [BitVec.getLsbD_setWidth]
  by_cases h256 : j < 256
  · simp only [h256, decide_true, Bool.true_and]
    exact BitVec.getLsbD_of_ge o.caller j (by omega)
  · simp [h256]

private theorem shr_or_shl_shr (caller amount : Word)
    (hcaller : ∀ j, 160 ≤ j → caller.getLsbD j = false) :
    Evm.shr 96 (Evm.or (Evm.shl 96 caller) (Evm.shr 160 amount)) = caller := by
  unfold Evm.shr Evm.or Evm.shl
  simp only [show (96 : Word).ult 256 = true from rfl,
    show (160 : Word).ult 256 = true from rfl, Bool.cond_true, BitVec.ushiftRight_eq',
    BitVec.shiftLeft_eq']
  apply BitVec.eq_of_getLsbD_eq
  intro j hj
  have hshamt160 : (160 : Word).toNat = 160 := rfl
  have hshamt96 : (96 : Word).toNat = 96 := rfl
  have hout : amount.getLsbD (160 + (96 + j)) = false :=
    BitVec.getLsbD_of_ge amount _ (by omega)
  by_cases hj160 : j < 160
  · have hshift : 96 + j < 256 := by omega
    simp only [BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or, BitVec.getLsbD_shiftLeft,
      hshamt160, hshamt96, hshift, decide_true, Bool.true_and, Bool.not_false,
      show 96 + j - 96 = j by omega, show ¬(96 + j < 96) by omega, decide_false,
      Bool.true_and, Bool.or_false, hj, hout, Bool.false_or]
  · have hshift : ¬(96 + j < 256) := by omega
    simp only [BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or, BitVec.getLsbD_shiftLeft,
      hshamt160, hshamt96, hshift, decide_false, Bool.false_and, Bool.false_or,
      hout, hcaller j (by omega)]

private theorem rawBalanceSlot_eq (o : Oracle) :
    rawBalanceSlot o = balanceSlot o (o.caller.setWidth 256) := by
  unfold rawBalanceSlot balanceSlot wordHash
  apply congrArg o.keccak
  rw [rawRead_eq]
  rw [Mem.read_store_same]

private theorem rawTopic_eq (o : Oracle) (call : Call) :
    rawTopic o call = BitVec.setWidth 256 o.caller := by
  unfold rawTopic
  set caller : Word := BitVec.setWidth 256 o.caller with hcaller
  set amount : Word := BitVec.ofNat 256 call.callvalue with hamount
  have hload : (rawLoadMem o call).load 12 =
      Mem.load (Mem.initial.store 12
        (Evm.or (Evm.shl 96 caller) (Evm.shr 160 amount))) 12 := by
    unfold Mem.load
    rw [rawLoadRead_eq]
    rw [Mem.read_store_same]
  rw [hload, Mem.load_store_same]
  exact shr_or_shl_shr caller amount (setWidth_getLsbD_ge o)

private theorem read_seed_eq (dst : Word) :
    (((Mem.initial.store 12 2275545506).store 0 dst).read 12 32) =
      Mem.wordBytes (Evm.or (Evm.shl 96 dst) (BitVec.ofNat 256 2275545506)) := by
  set caller : Word := dst with hcaller
  have hsplit := Mem.read_append ((Mem.initial.store 12 2275545506).store 0 caller) 12 20 12
  rw [show (20 + 12 : Nat) = 32 from rfl] at hsplit
  have h1 : (((Mem.initial.store 12 2275545506).store 0 caller).read 12 20) =
      (List.range 20).map (fun i => SolarTV.Memory.byte caller (12 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 0 32 _ 12 20 (by decide) (by decide)]
  have h2 : (((Mem.initial.store 12 2275545506).store 0 caller).read 32 12) =
      ((Mem.initial.store 12 2275545506).read 32 12) := by
    rw [Mem.read_store_disjoint _ 0 caller 32 12 (Or.inr (by decide))]
  have h3 : (Mem.initial.store 12 2275545506).read 32 12 =
      (List.range 12).map (fun i => SolarTV.Memory.byte (BitVec.ofNat 256 2275545506) (20 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 12 32 _ 32 12 (by decide) (by decide)]
    apply List.map_congr_left
    intro i hi
    simp
  rw [hsplit, h1, h2, h3]
  unfold Mem.wordBytes
  rw [show List.range 32 = List.range 20 ++ List.map (· + 20) (List.range 12) from by decide]
  rw [List.map_append]
  congr 1
  · apply List.map_congr_left
    intro i hi
    have hi : i < 20 := List.mem_range.mp hi
    exact byte_or_shl_seed_lt20 caller i hi
  · rw [List.map_map]
    apply List.map_congr_left
    intro i hi
    have hi : i < 12 := List.mem_range.mp hi
    exact byte_or_shl_seed_ge20 caller i hi

private theorem rawLoadReadFor_eq (dst amount : Word) :
    ((rawLoadMemFor dst amount).read 12 32) =
      Mem.wordBytes (Evm.or (Evm.shl 96 dst) (Evm.shr 160 amount)) := by
  set caller : Word := dst with hcaller
  set amt : Word := amount with hamount
  unfold rawLoadMemFor
  change (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amt).read 12 32) = _
  have hsplit := Mem.read_append ((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amt) 12 20 12
  rw [show (20 + 12 : Nat) = 32 from rfl] at hsplit
  have h1 : (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amt).read 12 20) =
      (List.range 20).map (fun i => SolarTV.Memory.byte caller (12 + i)) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_disjoint _ 32 32 _ 12 20 (Or.inl (by decide))]
    rw [Mem.read_expand]
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 0 32 _ 12 20 (by decide) (by decide)]
  have h2 : (((((Mem.initial.store 12 2275545506).store 0 caller).expand 12 32).store 32 amt).read 32 12) =
      (List.range 12).map (fun i => SolarTV.Memory.byte amt i) := by
    rw [Mem.store_eq_write]
    rw [Mem.read_write_inside _ 32 32 _ 32 12 (by decide) (by decide)]
    apply List.map_congr_left
    intro i hi
    simp
  rw [hsplit, h1, h2]
  unfold Mem.wordBytes
  rw [show List.range 32 = List.range 20 ++ List.map (· + 20) (List.range 12) from by decide]
  rw [List.map_append]
  congr 1
  · apply List.map_congr_left
    intro i hi
    have hi : i < 20 := List.mem_range.mp hi
    exact byte_or_shl_shr_lt20 caller amt i hi
  · rw [List.map_map]
    apply List.map_congr_left
    intro i hi
    have hi : i < 12 := List.mem_range.mp hi
    exact byte_or_shl_shr_ge20 caller amt i hi

private theorem word_lt_two_pow_160 {w : Word}
    (h : ¬ (BitVec.ofNat 256 (2 ^ 160 - 1) : Word) < w) : w.toNat < 2 ^ 160 := by
  rw [BitVec.lt_def] at h
  have hmax : (BitVec.ofNat 256 (2 ^ 160 - 1) : Word).toNat = 2 ^ 160 - 1 := by
    rw [BitVec.toNat_ofNat]
    exact Nat.mod_eq_of_lt (by norm_num)
  omega

private theorem getLsbD_false_of_toNat_lt {w : Word} (h : w.toNat < 2 ^ 160)
    (j : Nat) (hj : 160 ≤ j) : w.getLsbD j = false := by
  unfold BitVec.getLsbD
  exact Nat.testBit_lt_two_pow
    (Nat.lt_of_lt_of_le h (Nat.pow_le_pow_right (by decide) hj))

private theorem rawTopicFor_eq (dst amount : Word)
    (hbits : ∀ j, 160 ≤ j → dst.getLsbD j = false) :
    Evm.shr 96 ((rawLoadMemFor dst amount).load 12) = dst := by
  have hload : (rawLoadMemFor dst amount).load 12 =
      Mem.load (Mem.initial.store 12
        (Evm.or (Evm.shl 96 dst) (Evm.shr 160 amount))) 12 := by
    unfold Mem.load
    rw [rawLoadReadFor_eq]
    rw [Mem.read_store_same]
  rw [hload, Mem.load_store_same]
  exact shr_or_shl_shr dst amount hbits

private theorem rawTransferToSlot_eq (o : Oracle) (call : Call) :
    rawTransferToSlot o call = balanceSlot o (calldataWord call 4) := by
  unfold rawTransferToSlot balanceSlot wordHash
  apply congrArg o.keccak
  rw [read_seed_eq]
  rw [Mem.read_store_same]

private theorem rawTransferTopic_eq (o : Oracle) (call : Call)
    (haddr : ¬ (BitVec.ofNat 256 (2 ^ 160 - 1) : Word) < calldataWord call 4) :
    Evm.shr 96 ((rawLoadMemFor (calldataWord call 4) (calldataWord call 36)).load 12) =
      calldataWord call 4 :=
  rawTopicFor_eq _ _ (getLsbD_false_of_toNat_lt (word_lt_two_pow_160 haddr))

theorem rawMintObservation_eq (o : Oracle) (call : Call) :
    rawMintObservation o call = mintObservation o call := by
  unfold rawMintObservation mintObservation
  rw [rawBalanceSlot_eq, rawTopic_eq]

theorem rawTransferObservation_eq (o : Oracle) (call : Call)
    (haddr : ¬ (BitVec.ofNat 256 (2 ^ 160 - 1) : Word) < calldataWord call 4) :
    rawTransferObservation o call = transferObservation o call := by
  dsimp only [rawTransferObservation, transferObservation]
  rw [rawBalanceSlot_eq, rawTransferToSlot_eq, rawTransferTopic_eq o call haddr]


set_option maxHeartbeats 2500000 in
theorem deposit_behavior_raw (o : Oracle) (call : Call)
    (hsel : selector call = 0xd0e30db0)
    (hsize : ¬ BitVec.ofNat 256 call.calldata.size < 4) :
    observed o call = some (rawMintObservation o call) := by
  unfold selector at hsel
  unfold observed rawMintObservation rawBalanceSlot rawTopic rawLoadMem rejected payload program
  unfold totalSupplySlot
  sym_exec

set_option maxHeartbeats 2500000 in
theorem receive_behavior_raw (o : Oracle) (call : Call)
    (hsize : call.calldata.size = 0) :
    observed o call = some (rawMintObservation o call) := by
  unfold observed rawMintObservation rawBalanceSlot rawTopic rawLoadMem rejected payload program
  unfold totalSupplySlot
  sym_exec

theorem deposit_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0xd0e30db0)
    (hsize : ¬ BitVec.ofNat 256 call.calldata.size < 4) :
    observed o call = some (mintObservation o call) := by
  rw [deposit_behavior_raw o call hsel hsize, rawMintObservation_eq]

theorem receive_behavior (o : Oracle) (call : Call)
    (hsize : call.calldata.size = 0) :
    observed o call = some (mintObservation o call) := by
  rw [receive_behavior_raw o call hsize, rawMintObservation_eq]

set_option maxHeartbeats 5000000 in
theorem transfer_behavior_raw (o : Oracle) (call : Call)
    (hsel : selector call = 0xa9059cbb) (hv : call.callvalue = 0)
    (hsize : ¬ BitVec.ofNat 256 call.calldata.size < 68)
    (haddr : ¬ (BitVec.ofNat 256 (2 ^ 160 - 1) : Word) < calldataWord call 4) :
    observed o call = some (rawTransferObservation o call) := by
  unfold selector at hsel
  unfold observed rawTransferObservation rawBalanceSlot rawTransferToSlot rawLoadMemFor
    rejected payload program
  sym_exec

theorem transfer_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0xa9059cbb) (hv : call.callvalue = 0)
    (hsize : ¬ BitVec.ofNat 256 call.calldata.size < 68)
    (haddr : ¬ (BitVec.ofNat 256 (2 ^ 160 - 1) : Word) < calldataWord call 4) :
    observed o call = some (transferObservation o call) := by
  rw [transfer_behavior_raw o call hsel hv hsize haddr, rawTransferObservation_eq o call haddr]

end Certified.WETHSymbolic
