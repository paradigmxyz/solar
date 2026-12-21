import ModelAdapters

/-!
# Entry: `echo`'s NatSpec, stated and proved on the exact runtime bytes

`echo(bool enabled, uint256 value)` carries `succeeds-if msg.value == 0 && enabled` and
`ensures result == value`. Stated on EthLib's Osaka (`.fusaka`) frame running the exact runtime
bytes, for a call with `echo`'s selector and a full ABI head: from the path's gas threshold on, the
call succeeds exactly when the value is zero and `enabled` is the word 1, and then returns `value`'s
word, with the path's charge deducted; otherwise it reverts with no data. Below the threshold it is
out of gas. The proof is the backend's `eth_adapter` (every executed instruction, its gas and the
exhaustion point checked against EthLib) and the definition of the path's terminal.
-/

namespace EntryCertificate
open BackendAdapter
open SolarTVBackend.Execution (Journal readWord wordBytes)
open SolarTVBackend.EVM.State (Stop)
open SolarTVBackend.EVM.State.BudgetedPath
open SolarTVBackend.EVM.State.SymbolicEntry
open BackendRules
open EthLib.Base EthLib.Execution.State EthLib.Execution.Evm
set_option autoImplicit false

/-- A journal for the backend's terminal; `Entry` neither reads nor writes it. -/
def journalP : Journal := { accounts := [], original := [], warmAddresses := [], warmSlots := [] }

/-- **`echo`'s NatSpec on the exact bytes.** -/
theorem echo_property (msg : Message .fusaka) (codeBound : msg.code = runtime)
    (state : TransactionState) (substate : Substate) (limit gas : Nat)
    (children : MessageRunner .fusaka Nat limit) (fits : gas ≤ limit)
    (selector : Evm.shr 224#256 (readWord (environment msg).input 0) = 2404511224#256)
    (head : 68 ≤ msg.data.size) (bounded : msg.data.size < 2 ^ 256) :
    ∃ exit, run limit children (startFrame msg state substate gas) fits = .ok exit ∧
      exit.state = state ∧ exit.substate = substate ∧
      (gas < required (fees (environment msg)) → observe exit = ⟨.outOfGas, [], 0⟩) ∧
      (¬ gas < required (fees (environment msg)) →
        ((environment msg).value = 0#256 ∧ readWord (environment msg).input 4 = 1#256 →
          observe exit = ⟨.success, wordBytes (readWord (environment msg).input 36 + 1#256),
            gas - charged (fees (environment msg))⟩) ∧
        (¬ ((environment msg).value = 0#256 ∧ readWord (environment msg).input 4 = 1#256) →
          (observe exit).stop = .reverted ∧ (observe exit).output = [])) := by
  obtain ⟨exit, executed, hs, hss, observed⟩ :=
    eth_adapter msg state substate journalP limit gas children fits
  have sameMsg : {msg with code := runtime} = msg := by rw [← codeBound]
  have sameRun := congrArg
    (fun message : Message .fusaka =>
      run limit children {startFrame message state substate 0 with gas} fits)
    sameMsg
  have nativeRun : run limit children (startFrame msg state substate gas) fits = .ok exit :=
    sameRun.symm.trans executed
  refine ⟨exit, nativeRun, hs, hss, fun h => by rw [observed, if_pos h], fun h => ?_⟩
  rw [observed, if_neg h]
  have hlen : (environment msg).input.length = msg.data.size := by
    simp [environment, length_bytes]
  have g1 : Evm.sub 2404511224#256 (Evm.shr 224#256 (readWord (environment msg).input 0)) =
      0#256 := by
    rw [selector]; simp [Evm.sub]
  have g2 : Evm.lt (BitVec.ofNat 256 (environment msg).input.length) 68#256 = 0#256 := by
    rw [hlen]
    simp only [Evm.lt, BitVec.ult, BitVec.toNat_ofNat, Nat.mod_eq_of_lt bounded]
    have : ¬ msg.data.size < 68 := by omega
    simp [this]
  constructor
  · rintro ⟨hv, ha⟩
    simp [terminal, hv, ha, g1, g2, Evm.gt, Evm.or, Evm.iszero, fundedStop, fundedData]
  · intro hn
    by_cases hv : (environment msg).value = 0#256
    · have ha : readWord (environment msg).input 4 ≠ 1#256 := fun ha => hn ⟨hv, ha⟩
      by_cases h0 : readWord (environment msg).input 4 = 0#256
      · simp [terminal, hv, h0, g1, g2, Evm.gt, Evm.or, Evm.iszero, fundedStop, fundedData]
      · have hgt : (1#256).ult (readWord (environment msg).input 4) = true := by
          simp only [BitVec.ult, decide_eq_true_eq]
          have a0 : (readWord (environment msg).input 4).toNat ≠ 0 := by
            intro e; exact h0 (BitVec.eq_of_toNat_eq (by simpa using e))
          have a1 : (readWord (environment msg).input 4).toNat ≠ 1 := by
            intro e; exact ha (BitVec.eq_of_toNat_eq (by simpa using e))
          simp; omega
        simp [terminal, hv, hgt, g1, g2, Evm.gt, Evm.or, Evm.iszero, fundedStop, fundedData]
    · simp [terminal, hv, fundedStop, fundedData]

#print axioms echo_property

end EntryCertificate
