import ERC20Symbolic.TokenTrees
import SolidCore.Refinement.Keccak.TwoWords

namespace Certified.ERC20Symbolic.SourceProof

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Generic
open SolidCore.Refinement.Shapes EvmRules

local notation "⟦" e "⟧[" ρ "]" => BitVec.ofNat 256 (WExpr.eval ρ e)

private theorem evalTransferTopic (ρ : Val) :
    WExpr.eval ρ (WExpr.lit 100389287136786176327247604509743168900146139575972864366142685224231313322991) =
      100389287136786176327247604509743168900146139575972864366142685224231313322991 := by
  rfl

private theorem evalZeroLit (ρ : Val) : WExpr.eval ρ (WExpr.lit 0) = 0 := rfl

@[simp] private theorem wordNat (ρ : Val) (e : WExpr) : (BitVec.ofNat 256 (e.eval ρ)).toNat = e.eval ρ :=
  Nat.mod_eq_of_lt (e.eval_lt ρ)

@[simp] private theorem wordEq (ρ : Val) (a b : WExpr) :
    (BitVec.ofNat 256 (a.eval ρ) = BitVec.ofNat 256 (b.eval ρ)) ↔ a.eval ρ = b.eval ρ := by
  rw [← BitVec.toNat_inj, wordNat, wordNat]

private theorem totalSupplySlot_eq : (totalSupplySlot : EvmRules.Word) = BitVec.ofNat 256 2 := rfl

private theorem pairBytes (a b : EvmRules.Word) :
    (((Mem.initial.store 0 a).store 32 b).read 0 64) =
      Generic.wordBytes a.toNat ++ Generic.wordBytes b.toNat := by
  unfold Mem.read
  apply read_two_words (off := 0)
  · intro i hi
    simp only [Mem.store, bytes_expand, Nat.zero_add]
    rw [if_neg (by omega), if_pos (by omega)]
    simpa using (ofNat_byte a.toNat i a.isLt).symm
  · intro i hi
    simp only [Mem.store, bytes_expand, Nat.zero_add]
    rw [if_pos (by omega)]
    simpa using (ofNat_byte b.toNat i b.isLt).symm

private theorem evalHash (ρ : Val) (o : Oracle) (h : HashOk o) (hh : ρ.hash = solHash) (a b : WExpr) :
    ⟦mkHash a b⟧[ρ] = pairHash o ⟦a⟧[ρ] ⟦b⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  rw [wordNat, pairHash, pairBytes, wordNat, wordNat, h _ _ (a.eval_lt ρ) (b.eval_lt ρ)]
  simpa only [WExpr.eval, hh] using mkHash_eval hh a b

private theorem oracleHash (caller : Nat) (ha : caller < 2^160) : HashOk (oracleFrom caller) :=
  fun a b _ _ => by
    rw [(oracleFrom_ok ha).2]
    exact Keccak.ethKeccak_twoWords a b

@[simp] private theorem evalPayload (ρ : Val) (w : WExpr) :
    (wordOBytes w).map (OByte.eval ρ) = payload ⟦w⟧[ρ] := by
  rw [← encodeWord_eval, encodeWord_eq]
  simp only [payload, Mem.read, Mem.store, bytes_expand, Nat.zero_add, List.map_map]
  apply List.map_congr_left
  intro i hi
  have hi' := List.mem_range.mp hi
  simp [hi', Solar.Assemble.byte_toNat _ _ hi', Nat.mod_eq_of_lt (w.eval_lt ρ)]

private theorem evalRead (ρ : Val) (hρ : ρ.Ok) (writes : Writes) (key : WExpr) :
    ⟦writes.read key⟧[ρ] = BitVec.ofNat 256 (Writes.store ρ writes ⟦key⟧[ρ].toNat) := by
  rw [Writes.eval_read hρ, wordNat]

private theorem evalSet (ρ : Val) (hρ : ρ.Ok) (writes : Writes) (key value : WExpr) (k : Nat) :
    Writes.store ρ (writes.set key value) k =
      (update (fun slot => BitVec.ofNat 256 (Writes.store ρ writes slot.toNat))
        ⟦key⟧[ρ] ⟦value⟧[ρ] (BitVec.ofNat 256 k)).toNat := by
  rw [Writes.store_set, update]
  by_cases he : key.eval ρ = k % Generic.wordSize
  · have hk : ⟦key⟧[ρ] = BitVec.ofNat 256 k := by
      apply BitVec.eq_of_toNat_eq
      rw [wordNat, BitVec.toNat_ofNat, he]
    rw [if_pos he, if_pos hk.symm, wordNat]
  · have hk : BitVec.ofNat 256 k ≠ ⟦key⟧[ρ] := by
      intro hn
      have eqNat := congrArg BitVec.toNat hn.symm
      rw [wordNat, BitVec.toNat_ofNat] at eqNat
      exact he eqNat
    rw [if_neg he, if_neg hk]
    rw [BitVec.toNat_ofNat, BitVec.toNat_ofNat, Writes.store_mod _ hρ, Nat.mod_eq_of_lt
      (Writes.store_word hρ k writes)]

private theorem rejectCode (ρ : Val) (code : Nat) :
    (litBytes 4 code).map (OByte.eval ρ) =
      ((Mem.initial.store 0 (BitVec.ofNat 256 code)).read 28 4).map BitVec.toNat := by
  simp only [litBytes, Mem.read, Mem.store, bytes_expand, List.map_map]
  apply List.map_congr_left
  intro i hi
  have hi' := List.mem_range.mp hi
  have h32 : 28 + i < 32 := by omega
  simp only [Function.comp_apply, OByte.eval, Nat.zero_le, Nat.zero_add, h32, and_self,
    if_true, Nat.sub_zero, Solar.Assemble.byte_toNat _ _ h32, BitVec.toNat_ofNat, Nat.mod_mod]
  rw [show 31 - (28 + i) = 4 - 1 - i by omega, div_pow_mod _ _ (by omega)]

private theorem evalReject (ρ : Val) (call : Call) (hstore : ρ.store = slotValue call.storage)
    (code : Nat) (args : List WExpr) :
    ((reject code args).eval ρ).obs =
      rejected call (BitVec.ofNat 256 code) (args.map fun a => ⟦a⟧[ρ]) := by
  simp only [reject, Tree.eval, Res.obs, rejected, Bool.false_eq_true, ↓reduceIte,
    List.map_append, rejectCode, hstore, Observable.mk.injEq, true_and, and_true, List.append_cancel_left_eq]
  induction args with
  | nil => rfl
  | cons car cdr ih =>
    simp only [List.flatMap_cons, List.map_cons, List.map_append, evalPayload, ih]

private theorem boolWordEq (ρ : Val) (a b : WExpr) :
    ((WExpr.bin .eq a b).eval ρ = 0) ↔ ⟦a⟧[ρ] ≠ ⟦b⟧[ρ] := by
  by_cases h : a.eval ρ = b.eval ρ <;> simp [WExpr.eval, BinOp.eval, wordEq, h]

private theorem boolWordLt (ρ : Val) (a b : WExpr) :
    ((WExpr.bin .lt a b).eval ρ = 0) ↔ ¬ ⟦a⟧[ρ] < ⟦b⟧[ρ] := by
  by_cases h : a.eval ρ < b.eval ρ <;>
    simp [WExpr.eval, BinOp.eval, BitVec.lt_def, Nat.mod_mod, h,
      Nat.mod_eq_of_lt (a.eval_lt ρ), Nat.mod_eq_of_lt (b.eval_lt ρ)]

private theorem wordAdd (ρ : Val) (a b : WExpr) :
    ⟦WExpr.bin .add a b⟧[ρ] = Evm.add ⟦a⟧[ρ] ⟦b⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  simp [WExpr.eval, BinOp.eval, Evm.add, BitVec.toNat_add,
    Nat.mod_eq_of_lt (a.eval_lt ρ), Nat.mod_eq_of_lt (b.eval_lt ρ), Nat.mod_mod]

private theorem wordSub (ρ : Val) (a b : WExpr) :
    ⟦WExpr.bin .sub a b⟧[ρ] = Evm.sub ⟦a⟧[ρ] ⟦b⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  simp [WExpr.eval, BinOp.eval, Evm.sub, BitVec.toNat_sub,
    Nat.mod_eq_of_lt (a.eval_lt ρ), Nat.mod_eq_of_lt (b.eval_lt ρ), Nat.mod_mod, Nat.add_comm]

private def asStore (ρ : Val) (writes : Writes) : EvmRules.Word → EvmRules.Word :=
  fun k => BitVec.ofNat 256 (Writes.store ρ writes k.toNat)

@[simp] private theorem asStore_set (ρ : Val) (hρ : ρ.Ok) (writes : Writes) (key value : WExpr) :
    asStore ρ (writes.set key value) = update (asStore ρ writes) ⟦key⟧[ρ] ⟦value⟧[ρ] := by
  funext k
  apply BitVec.eq_of_toNat_eq
  unfold asStore
  rw [BitVec.toNat_ofNat, Nat.mod_eq_of_lt (Writes.store_word hρ _ _)]
  simpa only [BitVec.ofNat_toNat, BitVec.setWidth_eq] using evalSet ρ hρ writes key value k.toNat

@[simp] private theorem asStore_read (ρ : Val) (hρ : ρ.Ok) (writes : Writes) (key : WExpr) :
    ⟦writes.read key⟧[ρ] = asStore ρ writes ⟦key⟧[ρ] := evalRead ρ hρ writes key

private theorem evalStorage (ρ : Val) (hρ : ρ.Ok) (writes : Writes) (k : Nat) :
    Writes.store ρ writes k = (asStore ρ writes (BitVec.ofNat 256 k)).toNat := by
  simp only [asStore, BitVec.toNat_ofNat, Nat.mod_eq_of_lt (Writes.store_word hρ _ _),
    Writes.store_mod ρ hρ]

private theorem storeEq (ρ : Val) (hρ : ρ.Ok) (writes : Writes) :
    Writes.store ρ writes = fun k => (asStore ρ writes (BitVec.ofNat 256 k)).toNat :=
  funext (evalStorage ρ hρ writes)

@[simp] private theorem evalLit (ρ : Val) (n : Nat) :
    ⟦WExpr.lit n⟧[ρ] = BitVec.ofNat 256 n := by
  apply BitVec.eq_of_toNat_eq
  rw [wordNat, BitVec.toNat_ofNat]
  rfl

@[simp] private theorem evalBalanceKey (ρ : Val) (o : Oracle) (hh : ρ.hash = solHash)
    (ho : HashOk o) (addr : WExpr) :
    ⟦balanceKey addr⟧[ρ] = balanceSlot o ⟦addr⟧[ρ] := by
  simp only [balanceKey, evalHash ρ o ho hh, evalLit, balanceSlot]
  rfl

@[simp] private theorem evalApprovalKey (ρ : Val) (o : Oracle) (hh : ρ.hash = solHash)
    (ho : HashOk o) (owner spender : WExpr) :
    ⟦approvalKey owner spender⟧[ρ] = allowanceSlot o ⟦owner⟧[ρ] ⟦spender⟧[ρ] := by
  simp only [approvalKey, evalHash ρ o ho hh, evalLit, allowanceSlot]
  rfl

private theorem wordZero : BitVec.ofNat 256 0 = (0 : EvmRules.Word) := rfl

private theorem wordMax : BitVec.ofNat 256 (Generic.wordSize - 1) =
    (0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff : EvmRules.Word) :=
  rfl

private theorem evalTransfer (ρ : Val) (o : Oracle) (call : Call) (ho : HashOk o)
    (hh : ρ.hash = solHash) (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (writes : Writes) (sender dst amount : WExpr) :
    ((transferTree writes sender dst amount).eval ρ).obs =
      transferObservation o call (asStore ρ writes) ⟦sender⟧[ρ] ⟦dst⟧[ρ] ⟦amount⟧[ρ] := by
  simp only [transferTree, transferObservation, guardZero, Tree.eval, boolWordEq,
    boolWordLt, evalLit, asStore_read _ hρ, evalBalanceKey ρ o hh ho,
    ite_not, wordZero]
  split_ifs
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0x96c6fd1e [.lit 0]
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0xec442f05 [.lit 0]
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, asStore_read _ hρ, evalBalanceKey ρ o hh ho] using
      evalReject ρ call hs 0xe450d38c
        [sender, writes.read (balanceKey sender), amount]
  · simp only [Res.obs, Bool.true_eq, ↓reduceIte, List.map_cons, List.map_nil, Log.eval,
      evalPayload, evalLit, storeEq ρ hρ, asStore_set _ hρ, asStore_read _ hρ,
      wordAdd, wordSub, evalBalanceKey ρ o hh ho, wordNat]
    rfl

private theorem evalApprove (ρ : Val) (o : Oracle) (call : Call) (ho : HashOk o)
    (hh : ρ.hash = solHash) (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (owner spender amount : WExpr)
    (hc : ⟦owner⟧[ρ] = o.caller.setWidth 256)
    (hsp : ⟦spender⟧[ρ] = calldataWord call 4)
    (ham : ⟦amount⟧[ρ] = calldataWord call 36) :
    ((approveTree owner spender amount).eval ρ).obs = approveObservation o call := by
  simp only [approveTree, guardZero, Tree.eval, boolWordEq, evalLit, hc, hsp, ham, ite_not, wordZero,
    approveObservation]
  split_ifs
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0xe602df05 [.lit 0]
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0x94280d62 [.lit 0]
  · simp only [Res.obs, approved, Bool.true_eq, ↓reduceIte, List.map_cons, List.map_nil, Log.eval,
      evalPayload, evalLit, storeEq ρ hρ, asStore_set _ hρ,
      evalApprovalKey ρ o hh ho, hc, hsp, ham]
    have howner := congrArg BitVec.toNat hc
    have hspender := congrArg BitVec.toNat hsp
    rw [wordNat] at howner hspender
    unfold asStore
    simp [howner, hspender, Writes.store, State.initial, hs, WExpr.eval, Generic.wordSize]

private theorem evalDelegate (ρ : Val) (o : Oracle) (call : Call) (ho : HashOk o)
    (hh : ρ.hash = solHash) (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (spender sender dst amount : WExpr)
    (hc : ⟦spender⟧[ρ] = o.caller.setWidth 256)
    (hsd : ⟦sender⟧[ρ] = calldataWord call 4)
    (hdst : ⟦dst⟧[ρ] = calldataWord call 36)
    (ham : ⟦amount⟧[ρ] = calldataWord call 68) :
    ((delegatedTree spender sender dst amount).eval ρ).obs = delegatedObservation o call := by
  have hst : asStore ρ [] = (State.initial call).storage := by
    unfold asStore
    simp [Writes.store, State.initial, hs]
  simp only [delegatedTree, delegatedObservation, guardZero, Tree.eval, boolWordEq, boolWordLt,
    evalLit, asStore_read _ hρ, evalApprovalKey ρ o hh ho, hc, hsd, hdst, ham, hst, ite_not, wordZero, wordMax]
  split_ifs
  · simpa only [hc, hsd, hdst, ham, hst] using
      evalTransfer ρ o call ho hh hρ hs [] sender dst amount
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, asStore_read _ hρ, evalApprovalKey ρ o hh ho,
        hc, hsd, hdst, ham, hst] using
      evalReject ρ call hs 0xfb8f41b2
        [spender, Writes.read [] (approvalKey sender spender), amount]
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0xe602df05 [.lit 0]
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0x94280d62 [.lit 0]
  · simpa only [asStore_set _ hρ, asStore_read _ hρ, wordSub, evalApprovalKey ρ o hh ho,
      hc, hsd, hdst, ham, hst] using
      evalTransfer ρ o call ho hh hρ hs
        (Writes.set [] (approvalKey sender spender)
          (.bin .sub (Writes.read [] (approvalKey sender spender)) amount)) sender dst amount

private theorem evalMint (ρ : Val) (o : Oracle) (call : Call) (ho : HashOk o)
    (hh : ρ.hash = solHash) (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (account amount : WExpr)
    (hacc : ⟦account⟧[ρ] = calldataWord call 4)
    (ham : ⟦amount⟧[ρ] = calldataWord call 36) :
    ((mintTree account amount).eval ρ).obs = mintObservation o call := by
  have hst : asStore ρ ([] : Writes) = (State.initial call).storage := by
    unfold asStore
    simp [Writes.store, State.initial, hs]
  unfold mintTree mintObservation
  rw [totalSupplySlot_eq]
  simp only [guardZero, Tree.eval, boolWordEq, boolWordLt, evalLit,
    asStore_read _ hρ,
    asStore_set _ hρ, evalBalanceKey ρ o hh ho, wordAdd, hst, hacc, ham, wordZero, ite_not]
  split_ifs
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0xec442f05 [.lit 0]
  · simpa only [List.flatMap_singleton, List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat,
      evalLit] using
      evalReject ρ call hs 0x4e487b71 [.lit 0x11]
  · have haccNat : account.eval ρ = (calldataWord call 4).toNat := by
      simpa only [wordNat] using congrArg BitVec.toNat hacc
    have hamNat : amount.eval ρ = (calldataWord call 36).toNat := by
      simpa only [wordNat] using congrArg BitVec.toNat ham
    simp [haccNat, hamNat, hst, Res.obs, List.map_cons, List.map_nil, Log.eval,
      evalPayload, evalLit, evalTransferTopic ρ, evalZeroLit ρ, storeEq ρ hρ, asStore_set _ hρ, asStore_read _ hρ,
      wordAdd, evalBalanceKey ρ o hh ho, wordNat]

private theorem evalBurn (ρ : Val) (o : Oracle) (call : Call) (ho : HashOk o)
    (hh : ρ.hash = solHash) (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (account amount : WExpr)
    (hacc : ⟦account⟧[ρ] = calldataWord call 4)
    (ham : ⟦amount⟧[ρ] = calldataWord call 36) :
    ((burnTree account amount).eval ρ).obs = burnObservation o call := by
  have hst : asStore ρ ([] : Writes) = (State.initial call).storage := by
    unfold asStore
    simp [Writes.store, State.initial, hs]
  unfold burnTree burnObservation
  rw [totalSupplySlot_eq]
  simp only [guardZero, Tree.eval, boolWordEq, boolWordLt, evalLit,
    asStore_read _ hρ,
    asStore_set _ hρ, evalBalanceKey ρ o hh ho, wordSub, hst, hacc, ham, wordZero, ite_not]
  split_ifs
  · simpa only [List.map_cons, List.map_nil, BitVec.ofNat_eq_ofNat, evalLit] using
      evalReject ρ call hs 0x96c6fd1e [.lit 0]
  · rw [evalReject ρ call hs 0xe450d38c
        [account, Writes.read [] (balanceKey account), amount]]
    simp [hst, List.map_cons, List.map_nil, asStore_read _ hρ,
      evalBalanceKey ρ o hh ho, hacc, ham]
  · have haccNat : account.eval ρ = (calldataWord call 4).toNat := by
      simpa only [wordNat] using congrArg BitVec.toNat hacc
    have hamNat : amount.eval ρ = (calldataWord call 36).toNat := by
      simpa only [wordNat] using congrArg BitVec.toNat ham
    simp [haccNat, hamNat, hst, Res.obs, List.map_cons, List.map_nil, Log.eval,
      evalPayload, evalLit, evalTransferTopic ρ, evalZeroLit ρ, storeEq ρ hρ, asStore_set _ hρ, asStore_read _ hρ,
      wordSub, evalBalanceKey ρ o hh ho, wordNat]

def abiCall (sel : Nat) (args : List Nat) (storage : List (Nat × Nat)) : Call :=
  ⟨Abi.calldata sel args, 0, storage⟩

def valuation (caller : Nat) (args : List Nat) (storage : List (Nat × Nat)) : Val :=
  ⟨args, slotValue storage, solHash, caller, 0⟩

def abiOffset (i : Nat) : EvmRules.Word := BitVec.ofNat 256 (4 + 32 * i)

theorem abiSelector (sel : Nat) (hs : sel < 2^32) (args : List Nat)
    (hw : ∀ w ∈ args, w < Generic.wordSize) (st : List (Nat × Nat)) :
    selector (abiCall sel args st) = BitVec.ofNat 256 sel :=
  (callFacts sel hs args hw st).selector

theorem abiCanonical (sel : Nat) (hs : sel < 2^32) (args : List Nat)
    (hw : ∀ w ∈ args, w < Generic.wordSize) (st : List (Nat × Nat)) (indices : List Nat)
    (hi : ∀ i ∈ indices, i < args.length ∧ 4 + 32*i < Generic.wordSize ∧ args[i]?.getD 0 < 2^160) :
    canonical (4 + 32 * args.length) (indices.map abiOffset) (abiCall sel args st) := by
  let facts := callFacts sel hs args hw st
  refine ⟨rfl, ?_, ?_⟩
  · rw [show (abiCall sel args st).calldata.size = _ from facts.size, BitVec.lt_def]
    exact Nat.lt_irrefl _
  · intro offset hoff
    obtain ⟨i, him, rfl⟩ := List.mem_map.mp hoff
    obtain ⟨hil, hib, hia⟩ := hi i him
    rw [BitVec.lt_def, show (calldataWord (abiCall sel args st) (abiOffset i)).toNat = _ from
      facts.args i hil hib]
    have hd : args.getD i 0 = args[i]?.getD 0 := List.getD_eq_getElem?_getD
    simp only [WExpr.eval, hd, BitVec.toNat_ofNat]
    have hm := Nat.mod_le (args[i]?.getD 0) Generic.wordSize
    rw [show (1461501637330902918203684832716283019655932542975 : EvmRules.Word).toNat =
      2^160 - 1 by decide]
    omega

private theorem abiArg (sel : Nat) (hs : sel < 2^32) (caller : Nat) (args : List Nat)
    (hw : ∀ w ∈ args, w < Generic.wordSize) (st : List (Nat × Nat))
    (i : Nat) (hi : i < args.length) (hf : 4 + 32 * i < Generic.wordSize) :
    ⟦WExpr.arg i⟧[valuation caller args st] = calldataWord (abiCall sel args st) (abiOffset i) := by
  apply BitVec.eq_of_toNat_eq
  rw [wordNat]
  exact ((callFacts sel hs args hw st).args i hi hf).symm

private theorem callerWordOf (caller : Nat) (ha : caller < 2^160) (args : List Nat)
    (st : List (Nat × Nat)) :
    ⟦WExpr.caller⟧[valuation caller args st] = (oracleFrom caller).caller.setWidth 256 := by
  apply BitVec.eq_of_toNat_eq
  rw [wordNat, (oracleFrom_ok ha).1, Solar.Assemble.address_toNat ha]
  exact Nat.mod_eq_of_lt (show caller < 2^256 by omega)

theorem evalApproveRule (caller spender amount : Nat) (hc : caller < 2^160)
    (hs : spender < 2^160) (hm : amount < Generic.wordSize) (st : List (Nat × Nat)) :
    (approveRule.eval (valuation caller [spender, amount] st)).obs =
      approveObservation (oracleFrom caller) (abiCall 0x095ea7b3 [spender, amount] st) := by
  change amount < 2^256 at hm
  have hw : ∀ w ∈ [spender, amount], w < Generic.wordSize := by simp [Generic.wordSize]; omega
  have clean : argsClean [2^160 - 1, 2^256 - 1] [spender, amount] = true := by
    simp [argsClean, argOk] <;> omega
  have hlist : (valuation caller [spender, amount] st).args = [spender, amount] := rfl
  unfold approveRule
  rw [paramGuards_eval _ _ hw, List.drop_zero, hlist, if_pos clean]
  exact evalApprove (valuation caller [spender, amount] st) _
    (abiCall 0x095ea7b3 [spender, amount] st) (oracleHash _ hc) rfl (slotValue_store st) rfl
    .caller (.arg 0) (.arg 1)
    (callerWordOf _ hc _ _) (abiArg _ (by decide) _ _ hw _ 0 (by simp) (by decide))
    (abiArg _ (by decide) _ _ hw _ 1 (by simp) (by decide))

theorem evalTransferRule (caller dst amount : Nat) (hc : caller < 2^160)
    (hd : dst < 2^160) (hm : amount < Generic.wordSize) (st : List (Nat × Nat)) :
    (transferRule.eval (valuation caller [dst, amount] st)).obs =
      transferObservation (oracleFrom caller) (abiCall 0xa9059cbb [dst, amount] st)
        (State.initial (abiCall 0xa9059cbb [dst, amount] st)).storage
        ((oracleFrom caller).caller.setWidth 256)
        (calldataWord (abiCall 0xa9059cbb [dst, amount] st) 4)
        (calldataWord (abiCall 0xa9059cbb [dst, amount] st) 36) := by
  change amount < 2^256 at hm
  have hw : ∀ w ∈ [dst, amount], w < Generic.wordSize := by simp [Generic.wordSize]; omega
  have clean : argsClean [2^160 - 1, 2^256 - 1] [dst, amount] = true := by
    simp [argsClean, argOk] <;> omega
  have hlist : (valuation caller [dst, amount] st).args = [dst, amount] := rfl
  unfold transferRule
  rw [paramGuards_eval _ _ hw, List.drop_zero, hlist, if_pos clean,
    evalTransfer (valuation caller [dst, amount] st) _ (abiCall 0xa9059cbb [dst, amount] st)
      (oracleHash _ hc) rfl (slotValue_store st) rfl,
    callerWordOf caller hc [dst, amount] st,
    abiArg 0xa9059cbb (by decide) caller [dst, amount] hw st 0 (by simp) (by decide),
    abiArg 0xa9059cbb (by decide) caller [dst, amount] hw st 1 (by simp) (by decide)]
  rfl

theorem evalDelegatedRule (caller sender dst amount : Nat) (hc : caller < 2^160)
    (hs : sender < 2^160) (hd : dst < 2^160) (hm : amount < Generic.wordSize) (st : List (Nat × Nat)) :
    (delegatedRule.eval (valuation caller [sender, dst, amount] st)).obs =
      delegatedObservation (oracleFrom caller) (abiCall 0x23b872dd [sender, dst, amount] st) := by
  change amount < 2^256 at hm
  have hw : ∀ w ∈ [sender, dst, amount], w < Generic.wordSize := by simp [Generic.wordSize]; omega
  have clean : argsClean [2^160 - 1, 2^160 - 1, 2^256 - 1] [sender, dst, amount] = true := by
    simp [argsClean, argOk] <;> omega
  have hlist : (valuation caller [sender, dst, amount] st).args = [sender, dst, amount] := rfl
  unfold delegatedRule
  rw [paramGuards_eval _ _ hw, List.drop_zero, hlist, if_pos clean]
  exact evalDelegate (valuation caller [sender, dst, amount] st) _
    (abiCall 0x23b872dd [sender, dst, amount] st) (oracleHash _ hc) rfl (slotValue_store st) rfl
    .caller (.arg 0) (.arg 1) (.arg 2)
    (callerWordOf _ hc _ _) (abiArg _ (by decide) _ _ hw _ 0 (by simp) (by decide))
    (abiArg _ (by decide) _ _ hw _ 1 (by simp) (by decide))
    (abiArg _ (by decide) _ _ hw _ 2 (by simp) (by decide))

theorem evalMintRule (caller account amount : Nat) (hc : caller < 2^160)
    (ha : account < 2^160) (hm : amount < Generic.wordSize) (st : List (Nat × Nat)) :
    (mintRule.eval (valuation caller [account, amount] st)).obs =
      mintObservation (oracleFrom caller) (abiCall 0x40c10f19 [account, amount] st) := by
  change amount < 2^256 at hm
  have hw : ∀ w ∈ [account, amount], w < Generic.wordSize := by simp [Generic.wordSize]; omega
  have clean : argsClean [2^160 - 1, 2^256 - 1] [account, amount] = true := by
    simp [argsClean, argOk] <;> omega
  have hlist : (valuation caller [account, amount] st).args = [account, amount] := rfl
  unfold mintRule
  rw [paramGuards_eval _ _ hw, List.drop_zero, hlist, if_pos clean,
    evalMint (valuation caller [account, amount] st) _ (abiCall 0x40c10f19 [account, amount] st)
      (oracleHash _ hc) rfl (slotValue_store st) rfl
      (.arg 0) (.arg 1)
      (abiArg 0x40c10f19 (by decide) caller [account, amount] hw st 0 (by simp) (by decide))
      (abiArg 0x40c10f19 (by decide) caller [account, amount] hw st 1 (by simp) (by decide))]

theorem evalBurnRule (caller account amount : Nat) (hc : caller < 2^160)
    (ha : account < 2^160) (hm : amount < Generic.wordSize) (st : List (Nat × Nat)) :
    (burnRule.eval (valuation caller [account, amount] st)).obs =
      burnObservation (oracleFrom caller) (abiCall 0x9dc29fac [account, amount] st) := by
  change amount < 2^256 at hm
  have hw : ∀ w ∈ [account, amount], w < Generic.wordSize := by simp [Generic.wordSize]; omega
  have clean : argsClean [2^160 - 1, 2^256 - 1] [account, amount] = true := by
    simp [argsClean, argOk] <;> omega
  have hlist : (valuation caller [account, amount] st).args = [account, amount] := rfl
  unfold burnRule
  rw [paramGuards_eval _ _ hw, List.drop_zero, hlist, if_pos clean,
    evalBurn (valuation caller [account, amount] st) _ (abiCall 0x9dc29fac [account, amount] st)
      (oracleHash _ hc) rfl (slotValue_store st) rfl
      (.arg 0) (.arg 1)
      (abiArg 0x9dc29fac (by decide) caller [account, amount] hw st 0 (by simp) (by decide))
      (abiArg 0x9dc29fac (by decide) caller [account, amount] hw st 1 (by simp) (by decide))]

end Certified.ERC20Symbolic.SourceProof
