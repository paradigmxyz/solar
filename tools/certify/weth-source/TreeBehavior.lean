import WETHSymbolic.Trees
import SolidCore.Refinement.Keccak.TwoWords

namespace Certified.WETHSymbolic.SourceProof

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Generic
open SolidCore.Refinement.Shapes EvmRules

local notation "⟦" e "⟧[" ρ "]" => BitVec.ofNat 256 (WExpr.eval ρ e)

private theorem wordNat (ρ : Val) (e : WExpr) : (BitVec.ofNat 256 (e.eval ρ)).toNat = e.eval ρ :=
  Nat.mod_eq_of_lt (e.eval_lt ρ)

@[simp] private theorem wordEq (ρ : Val) (a b : WExpr) :
    (BitVec.ofNat 256 (a.eval ρ) = BitVec.ofNat 256 (b.eval ρ)) ↔ a.eval ρ = b.eval ρ := by
  rw [← BitVec.toNat_inj, wordNat, wordNat]

private theorem evalTransferTopic (ρ : Val) :
    WExpr.eval ρ (.lit transferEventTopic) =
      100389287136786176327247604509743168900146139575972864366142685224231313322991 := by
  simp only [WExpr.eval, transferEventTopic,
    Nat.mod_eq_of_lt (by decide : 100389287136786176327247604509743168900146139575972864366142685224231313322991 < 2 ^ 256)]

private theorem evalTransferTopicLit (ρ : Val) :
    WExpr.eval ρ (.lit 100389287136786176327247604509743168900146139575972864366142685224231313322991) =
      100389287136786176327247604509743168900146139575972864366142685224231313322991 :=
  evalTransferTopic ρ

private theorem evalZeroLit (ρ : Val) : WExpr.eval ρ (.lit 0) = 0 := rfl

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

private theorem wordOr (ρ : Val) (a b : WExpr) :
    ⟦WExpr.bin .or a b⟧[ρ] = Evm.or ⟦a⟧[ρ] ⟦b⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  simp only [WExpr.eval, BinOp.eval, Evm.or, BitVec.toNat_or, BitVec.toNat_ofNat,
    Generic.wordSize, Nat.mod_mod]
  have ha : a.eval ρ < 2 ^ 256 := a.eval_lt ρ
  have hb : b.eval ρ < 2 ^ 256 := b.eval_lt ρ
  rw [Nat.mod_eq_of_lt ha, Nat.mod_eq_of_lt hb]
  exact Nat.mod_eq_of_lt (Nat.or_lt_two_pow ha hb)

private theorem wordShl (ρ : Val) (a b : WExpr) (ha : a.eval ρ < 256) :
    ⟦WExpr.bin .shl a b⟧[ρ] = Evm.shl ⟦a⟧[ρ] ⟦b⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  have halt : (BitVec.ofNat 256 (a.eval ρ)).ult 256 := by
    rw [BitVec.ult_iff_toNat_lt, wordNat]; exact ha
  simp only [WExpr.eval, BinOp.eval, Evm.shl, halt, Bool.cond_true, BitVec.shiftLeft_eq',
    BitVec.toNat_shiftLeft, BitVec.toNat_ofNat, ha, ↓reduceIte,
    wordNat (ρ := ρ) a, wordNat (ρ := ρ) b, Nat.shiftLeft_eq, Nat.mod_mod]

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

private theorem wordBytes_eq_read (w : EvmRules.Word) :
    (Mem.initial.store 0 w).read 0 32 = Generic.wordBytes w.toNat := by
  apply List.ext_getElem
  · simp [Mem.read, Generic.wordBytes]
  · intro i h1 h2
    have hi : i < 32 := by simpa [Mem.read, Generic.wordBytes] using h2
    simp only [Mem.read, Generic.wordBytes, List.getElem_map, List.getElem_range]
    have hi : i < 32 := by simpa [Generic.wordBytes] using h2
    have hc : (0 : Nat) ≤ i ∧ i < 32 := by omega
    simp only [Mem.store, Mem.bytes_expand, Mem.initial, hc, and_self, ↓reduceIte,
      Nat.sub_zero, Nat.zero_add]
    apply BitVec.eq_of_toNat_eq
    unfold SolarTV.Memory.byte
    simp only [BitVec.toNat_setWidth, BitVec.toNat_ofNat]
    rw [BitVec.toNat_ushiftRight, Nat.shiftRight_eq_div_pow]
    congr 1
    have hpow : (256 : Nat) ^ (31 - i) = 2 ^ (8 * (31 - i)) := by
      rw [show (256 : Nat) = 2 ^ 8 by norm_num, Nat.pow_mul]
    rw [hpow]

private theorem solWordBytes_eq_map (w : Nat) :
    solWordBytes w = (Generic.wordBytes w).map BitVec.toNat := by
  unfold solWordBytes Generic.wordBytes
  simp only [List.map_map, Function.comp_def, BitVec.toNat_ofNat]

theorem oracle_wordHash (caller : Nat) (hc : caller < 2^160) (w : EvmRules.Word) :
    (oracleFrom caller).keccak ((Mem.initial.store 0 w).read 0 32) =
      BitVec.ofNat 256 (solWordHash w.toNat) := by
  rw [wordBytes_eq_read, (oracleFrom_ok hc).2]
  set bs : List UInt8 := (Generic.wordBytes w.toNat).map UInt8.ofBitVec with hbs
  have hlen : bs.length = 32 := by
    simp [hbs, Generic.wordBytes]
  have hmap : bs.map UInt8.toNat = solWordBytes w.toNat := by
    rw [hbs, List.map_map, solWordBytes_eq_map]
    congr 1
  apply BitVec.eq_of_toNat_eq
  rw [BitVec.toNat_ofNat]
  have hfn := Keccak.fromBeBytes_toNat
    (EthLib.Cryptography.Hash.Keccak.keccak256 (⟨bs.toArray⟩ : ByteArray))
  have hk : List.map UInt8.toNat
      (EthLib.Cryptography.Hash.Keccak.keccak256 (⟨bs.toArray⟩ : ByteArray)).toList =
      EvmYul.SpongeHash.Keccak256.keccak256Bytes (List.map UInt8.toNat bs) :=
    (Keccak.keccak256_32 bs hlen).symm
  have hmap' : EvmYul.SpongeHash.Keccak256.keccak256Bytes (List.map UInt8.toNat bs) =
      EvmYul.SpongeHash.Keccak256.keccak256Bytes (solWordBytes (BitVec.toNat w)) :=
    congrArg EvmYul.SpongeHash.Keccak256.keccak256Bytes hmap
  unfold solWordHash Generic.wordSize
  rw [EthLib.Execution.Evm.keccak]
  rw [hfn]
  calc
    EthLib.Base.bytesToNat (EthLib.Cryptography.Hash.Keccak.keccak256
        (⟨bs.toArray⟩ : ByteArray)).toList % 2 ^ 256
        = SolidCore.Solidity.Source.bytesToWordBE
            (List.map UInt8.toNat (EthLib.Cryptography.Hash.Keccak.keccak256
              (⟨bs.toArray⟩ : ByteArray)).toList) :=
          (Keccak.bytesToWordBE_map _).symm
    _ = SolidCore.Solidity.Source.bytesToWordBE
          (EvmYul.SpongeHash.Keccak256.keccak256Bytes (List.map UInt8.toNat bs)) :=
        congrArg _ hk
    _ = SolidCore.Solidity.Source.bytesToWordBE
          (EvmYul.SpongeHash.Keccak256.keccak256Bytes (solWordBytes (BitVec.toNat w))) :=
        congrArg _ hmap'
    _ = EvmYul.SpongeHash.Keccak256.wordFromBytesBE
          (EvmYul.SpongeHash.Keccak256.keccak256Bytes (solWordBytes (BitVec.toNat w))) % 2 ^ 256 :=
        SolidCore.Refinement.Generic.bytesToWordBE_eq_wordFrom _
    _ = EvmYul.SpongeHash.Keccak256.wordFromBytesBE
          (EvmYul.SpongeHash.Keccak256.keccak256Bytes (solWordBytes (BitVec.toNat w))) %
          2 ^ 256 % 2 ^ 256 := by rw [Nat.mod_mod]

private theorem evalBalanceKey (ρ : Val) (o : Oracle)
    (hword : ∀ w : EvmRules.Word,
      o.keccak ((Mem.initial.store 0 w).read 0 32) =
        BitVec.ofNat 256 (solWordHash w.toNat))
    (dst : WExpr) :
    ⟦mintBalanceKey dst⟧[ρ] = balanceSlot o ⟦dst⟧[ρ] := by
  apply BitVec.eq_of_toNat_eq
  rw [wordNat]
  unfold mintBalanceKey balanceSlot wordHash
  rw [hword]
  have harg : (Evm.or (Evm.shl 96 ⟦dst⟧[ρ]) (BitVec.ofNat 256 2275545506)).toNat =
      (WExpr.bin .or (.bin .shl (.lit 96) dst) (.lit 2275545506)).eval ρ := by
    have hshl := wordShl ρ (.lit 96) dst (by simp [WExpr.eval, Generic.wordSize])
    have hlit : (⟦WExpr.lit 96⟧[ρ]) = (96 : Word) := rfl
    rw [hlit] at hshl
    rw [← wordNat (ρ := ρ) (.bin .or (.bin .shl (.lit 96) dst) (.lit 2275545506))]
    rw [wordOr ρ (.bin .shl (.lit 96) dst) (.lit 2275545506), hshl, evalLit]
  rw [harg]
  simp [WExpr.eval, Generic.wordSize, Nat.mod_mod, BitVec.toNat_ofNat]

private theorem evalMint (ρ : Val) (o : Oracle) (call : Call)
    (hword : ∀ w : EvmRules.Word,
      o.keccak ((Mem.initial.store 0 w).read 0 32) =
        BitVec.ofNat 256 (solWordHash w.toNat))
    (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (dst amount : WExpr)
    (hdst : ⟦dst⟧[ρ] = o.caller.setWidth 256)
    (ham : ⟦amount⟧[ρ] = BitVec.ofNat 256 call.callvalue) :
    ((mintTree dst amount).eval ρ).obs = mintObservation o call := by
  have hst : asStore ρ [] = (State.initial call).storage := by
    unfold asStore
    simp [Writes.store, State.initial, hs]
  unfold mintTree mintObservation
  simp only [Tree.eval, boolWordLt, evalLit, totalSupplySlot, mintSupplySlot, asStore_read _ hρ,
    asStore_set _ hρ, evalBalanceKey ρ o hword, wordAdd, hst, hdst, ham,
    wordNat, Nat.mod_mod, ite_not]
  have hdstNat : dst.eval ρ = (o.caller.setWidth 256).toNat := by
    simpa only [wordNat] using congrArg BitVec.toNat hdst
  have hamNat : amount.eval ρ = (BitVec.ofNat 256 call.callvalue).toNat := by
    simpa only [wordNat] using congrArg BitVec.toNat ham
  by_cases hover : Evm.add
      ((State.initial call).storage (BitVec.ofNat 256 96006856662521017420))
      (BitVec.ofNat 256 call.callvalue) <
      (State.initial call).storage (BitVec.ofNat 256 96006856662521017420)
  · simp only [hover, true_iff, if_true, Res.obs, Bool.false_eq_true, Bool.true_eq,
      ↓reduceIte, List.map_nil, rejected, List.flatMap_nil, List.append_nil,
      rejectCode ρ 0xe5cfe957, hs]
  · simp only [hover, if_false, Res.obs, Bool.false_eq_true, Bool.true_eq, ↓reduceIte,
      List.map_cons, List.map_nil, Log.eval, evalPayload, evalLit, evalTransferTopic ρ,
      evalZeroLit ρ, storeEq ρ hρ, asStore_set _ hρ, asStore_read _ hρ, wordAdd,
      evalBalanceKey ρ o hword, hst, hdst, hdstNat, ham, BitVec.ofNat_toNat,
      BitVec.setWidth_eq]

private theorem evalTransfer (ρ : Val) (o : Oracle) (call : Call)
    (hword : ∀ w : EvmRules.Word,
      o.keccak ((Mem.initial.store 0 w).read 0 32) =
        BitVec.ofNat 256 (solWordHash w.toNat))
    (hρ : ρ.Ok) (hs : ρ.store = slotValue call.storage)
    (sender dst amount : WExpr)
    (hsender : ⟦sender⟧[ρ] = o.caller.setWidth 256)
    (hdst : ⟦dst⟧[ρ] = calldataWord call 4)
    (ham : ⟦amount⟧[ρ] = calldataWord call 36) :
    ((transferTree sender dst amount).eval ρ).obs = transferObservation o call := by
  have hst : asStore ρ [] = (State.initial call).storage := by
    unfold asStore
    simp [Writes.store, State.initial, hs]
  unfold transferTree transferObservation
  simp only [Tree.eval, boolWordLt, evalLit, transferEventTopic, asStore_read _ hρ,
    asStore_set _ hρ, evalBalanceKey ρ o hword, wordAdd, wordSub, hst, hsender, hdst, ham,
    wordNat, Nat.mod_mod, ite_not]
  have hsenderNat : sender.eval ρ = (o.caller.setWidth 256).toNat := by
    simpa only [wordNat] using congrArg BitVec.toNat hsender
  have hdstNat : dst.eval ρ = (calldataWord call 4).toNat := by
    simpa only [wordNat] using congrArg BitVec.toNat hdst
  have hamNat : amount.eval ρ = (calldataWord call 36).toNat := by
    simpa only [wordNat] using congrArg BitVec.toNat ham
  by_cases hfail : (State.initial call).storage (balanceSlot o (o.caller.setWidth 256)) <
      calldataWord call 36
  · simp only [hfail, true_iff, if_true, Res.obs, Bool.false_eq_true, Bool.true_eq,
      ↓reduceIte, List.map_nil, rejected, List.flatMap_nil, List.append_nil,
      rejectCode ρ 0xf4d678b8, hs]
  · simp only [BitVec.ofNat_eq_ofNat] at hfail
    simp only [hfail, if_false, Res.obs, Bool.false_eq_true, Bool.true_eq, ↓reduceIte,
      List.map_cons, List.map_nil, Log.eval, evalPayload, evalLit, evalTransferTopicLit ρ,
      storeEq ρ hρ, asStore_set _ hρ, asStore_read _ hρ, wordAdd, wordSub,
      evalBalanceKey ρ o hword, hst, hsender, hdst, ham, hsenderNat, hdstNat, hamNat,
      BitVec.ofNat_toNat, BitVec.ofNat_eq_ofNat, BitVec.setWidth_eq]

def valuationValue (caller value : Nat) (args : List Nat) (st : List (Nat × Nat)) : Val :=
  ⟨args, slotValue st, solHash, caller, value⟩

theorem evalDepositRule (caller value : Nat) (hc : caller < 2^160)
    (hv : value < 2^256) (st : List (Nat × Nat)) (call : Call)
    (hcall : call.callvalue = value) (hst : call.storage = st) :
    (depositRule.eval (valuationValue caller value [] st)).obs =
      mintObservation (oracleFrom caller) call := by
  have hword := oracle_wordHash caller hc
  have hρ : (valuationValue caller value [] st).Ok := slotValue_store st
  have hstore : (valuationValue caller value [] st).store = slotValue call.storage := by
    rw [hst]; rfl
  have hdst : ⟦WExpr.caller⟧[valuationValue caller value [] st] =
      (oracleFrom caller).caller.setWidth 256 := by
    apply BitVec.eq_of_toNat_eq
    rw [wordNat]
    simp only [valuationValue, WExpr.eval, oracleFrom, BitVec.toNat_setWidth,
      BitVec.toNat_ofNat]
    rw [Nat.mod_eq_of_lt hc, Nat.mod_eq_of_lt (by omega : caller < 2 ^ 256)]
  have ham : ⟦WExpr.callValue⟧[valuationValue caller value [] st] =
      BitVec.ofNat 256 call.callvalue := by
    apply BitVec.eq_of_toNat_eq
    rw [wordNat]
    simp only [valuationValue, WExpr.eval, hcall, BitVec.toNat_ofNat]
  unfold depositRule
  rw [paramGuards_eval _ _ (by simp [valuationValue, wordNat])]
  simp only [List.drop_zero, argsClean, if_true]
  exact evalMint _ _ call hword hρ hstore .caller .callValue hdst ham

theorem evalTransferRule (caller dst amount : Nat) (hc : caller < 2^160)
    (hd : dst < 2^160) (hm : amount < 2^256) (st : List (Nat × Nat)) :
    (transferRule.eval (valuationValue caller 0 [dst, amount] st)).obs =
      transferObservation (oracleFrom caller)
        (⟨Abi.calldata 0xa9059cbb [dst, amount], 0, st⟩ : Call) := by
  have hword := oracle_wordHash caller hc
  have hρ : (valuationValue caller 0 [dst, amount] st).Ok := slotValue_store st
  have hsender : ⟦WExpr.caller⟧[valuationValue caller 0 [dst, amount] st] =
      (oracleFrom caller).caller.setWidth 256 := by
    apply BitVec.eq_of_toNat_eq
    rw [wordNat]
    simp only [valuationValue, WExpr.eval, oracleFrom, BitVec.toNat_setWidth,
      BitVec.toNat_ofNat]
    rw [Nat.mod_eq_of_lt hc, Nat.mod_eq_of_lt (by omega : caller < 2 ^ 256)]
  have hw : ∀ w ∈ [dst, amount], w < Generic.wordSize := by
    simp [Generic.wordSize]; omega
  have hfacts := callFacts 0xa9059cbb (by decide) [dst, amount] hw st
  have hdst : ⟦WExpr.arg 0⟧[valuationValue caller 0 [dst, amount] st] =
      calldataWord (⟨Abi.calldata 0xa9059cbb [dst, amount], 0, st⟩ : Call) 4 := by
    apply BitVec.eq_of_toNat_eq
    rw [wordNat]
    have h := hfacts.args 0 (by simp) (by decide : (4 : Nat) < Generic.wordSize)
    simpa [valuationValue, WExpr.eval, Generic.wordSize, Nat.mod_mod, List.getD] using h.symm
  have ham : ⟦WExpr.arg 1⟧[valuationValue caller 0 [dst, amount] st] =
      calldataWord (⟨Abi.calldata 0xa9059cbb [dst, amount], 0, st⟩ : Call) 36 := by
    apply BitVec.eq_of_toNat_eq
    rw [wordNat]
    have h := hfacts.args 1 (by simp) (by decide : (36 : Nat) < Generic.wordSize)
    simpa [valuationValue, WExpr.eval, Generic.wordSize, Nat.mod_mod, List.getD] using h.symm
  unfold transferRule
  have clean : argsClean [2^160 - 1, 2^256 - 1] [dst, amount] = true := by
    simp only [argsClean, argOk_eq, Generic.wordSize]
    have hdle : dst ≤ 2^160 - 1 := by omega
    have hmle : amount ≤ 2^256 - 1 := by omega
    norm_num at hdle hmle ⊢
    omega
  rw [paramGuards_eval _ _ hw, List.drop_zero]
  simp only [valuationValue, List.length_cons, List.length_nil, List.drop_zero, clean, if_true]
  exact evalTransfer _ _ _ hword hρ rfl .caller (.arg 0) (.arg 1) hsender hdst ham

end Certified.WETHSymbolic.SourceProof
