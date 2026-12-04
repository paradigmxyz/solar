import WethRejectPair
import WethBeforeEmptyMatch
import WethAfterEmptyMatch

open SolarTV EvmRules Execution EVM.State EVM.ERC20Layout
set_option maxRecDepth 10000
set_option maxHeartbeats 5000000
set_option Elab.async false

namespace WethRecoveryPair
open EVM.PermitRefinement WethPair
open WethBefore (cfg owner spender amount)

theorem acceptsEmpty (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after)
    (selected : Evm.shr 224 (readWord env.input 0) = 3573918927)
    (large : 228 ≤ (BitVec.ofNat 256 env.input.length).toNat)
    (zeroValue : env.value = 0)
    (ownerWidth : Evm.shr 160 (readWord env.input 4) = 0)
    (spenderWidth : Evm.shr 160 (readWord env.input 36) = 0)
    (vWidth : Evm.gt (readWord env.input 132) 255 = 0)
    (ordinary : Evm.iszero (Evm.or (Evm.xor (readWord env.input 36)
      180847076211518657644945212059388835) (Evm.iszero (Evm.not (readWord env.input 68)))) = 0)
    (timely : Evm.lt (readWord env.input 100) (environmentValue (cfg block) 66 0) = 0)
    (emptyBefore : (account before 1).code = []) (emptyAfter : (account after 1).code = [])
    (depth : env.depth < 1024) (writable : env.isStatic = false)
    (recovered : Precompiles.Signatures.recover (WethBefore.payload env before block) = [])
    (matchesOwner : Evm.sub (owner env) (WethBefore.hash5 env before block) = 0)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    EVM.State.equivalent (cfg block) (WethAfter.cfg block) .refine
      (execute (oldFuel+272) (cfg block) before {(frame WethBefore.code env 0 [] []) with gas})
      (execute (newFuel+262) (WethAfter.cfg block) after {(frame WethAfter.code env 0 [] []) with gas}) := by
  have recoveredAfter : Precompiles.Signatures.recover (WethAfter.payload env after block) =
      [] := by
    rw [← recoveryPayload env before after block related]
    exact recovered
  have matchesAfter : Evm.sub (WethAfter.owner env) (WethAfter.hash5 env after block) = 0 := by
    rw [← recoveryDigest env before after block related]
    exact matchesOwner
  let old := WethBeforeEmptyMatch.success env before block selected large zeroValue ownerWidth spenderWidth
    vWidth ordinary timely emptyBefore depth writable recovered matchesOwner
  let new := WethAfterEmptyMatch.success env after block selected large zeroValue ownerWidth spenderWidth
    vWidth ordinary timely emptyAfter depth writable recoveredAfter matchesAfter
  let key := WethBefore.hash2 env before block
  let allowanceKey := WethBeforeEmptyMatch.hash6 env before block
  let nonce := Evm.add 1 (readSlot before env.address key)
  have keySame : WethAfter.hash2 env after block = key := rfl
  have allowSame : WethAfterEmptyMatch.hash6 env after block = allowanceKey := rfl
  have nonceSame : Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1 = nonce := by
    rw [← readSame env before after block related]
    exact BitVec.add_comm _ _
  have warm := warmed env before after block related
  let paidOld := warmAddress (WethBefore.recoveryWorld env before block) 1
  let paidNew := warmAddress (WethAfter.recoveryWorld env after block) 1
  have paid : eraseRoot (cfg block).root paidOld = eraseRoot (cfg block).root paidNew := by
    exact congrArg (fun world => warmAddress world 1) warm
  have recoveryFee : WethBeforeEmptyMatch.recoveryDebit env before block emptyBefore depth =
      WethAfterEmptyMatch.recoveryDebit env after block emptyAfter depth :=
    sameRecoveryDebit env before after block related emptyBefore emptyAfter depth
  obtain ⟨noncePrice, allowancePrice⟩ := prices (cfg block) env.address key nonce allowanceKey
    (amount env) paidOld paidNew paid
  have price1 : WethBeforeEmptyMatch.nonceDebit env before block writable =
      WethAfterEmptyMatch.nonceDebit env after block writable := by
    change _ = (storePrice (cfg block) paidNew env.address (WethAfter.hash2 env after block)
      (Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1)).gas
    rw [nonceSame, keySame]
    exact congrArg Storage.Price.gas noncePrice
  have price2 : WethBeforeEmptyMatch.allowanceDebit env before block writable =
      WethAfterEmptyMatch.allowanceDebit env after block writable := by
    change _ = (storePrice (cfg block)
      (storeSlot (cfg block) paidNew env.address (WethAfter.hash2 env after block)
        (Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1))
      env.address (WethAfterEmptyMatch.hash6 env after block) (amount env)).gas
    rw [allowSame,nonceSame,keySame]
    exact congrArg Storage.Price.gas allowancePrice
  have ordinaryBounds := budgetOrder env before after block related
    (WethBeforeEmptyMatch.recoveryDebit env before block emptyBefore depth)
    (WethBeforeEmptyMatch.nonceDebit env before block writable) (WethBeforeEmptyMatch.allowanceDebit env before block writable)
  have oldCosts : WethBeforeEmptyMatch.ordinaryCosts env before block =
      WethBefore.ordinaryCosts env before block := rfl
  have newCosts : WethAfterEmptyMatch.ordinaryCosts env after block =
      WethAfter.ordinaryCosts env after block := rfl
  have earlier : new.minimum ≤ old.minimum := by
    simpa only [new,old,WethBeforeEmptyMatch.success,WethAfterEmptyMatch.success,
      oldCosts,newCosts,← recoveryFee,← price1,← price2] using ordinaryBounds.1
  have cheaper : new.debit ≤ old.debit := by
    simpa only [new,old,WethBeforeEmptyMatch.success,WethAfterEmptyMatch.success,
      oldCosts,newCosts,← recoveryFee,← price1,← price2] using ordinaryBounds.2
  have effects : observe (cfg block) .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
      observe (WethAfter.cfg block) .exact ⟨.success,[],finalize new.lastWorld,0,0⟩ := by
    have agreement := settled (cfg block) env.address key nonce allowanceKey (amount env)
      [63486140976153616755203102783360879283472101686154884697241723088393386309925,owner env,spender env]
      (wordBytes (amount env)) (WethBefore.recoveryWorld env before block)
      (WethAfter.recoveryWorld env after block) warm
    change observe (cfg block) .exact
        ⟨.success,[],finalize (WethBeforeEmptyMatch.exitWorld env before block),0,0⟩ =
      observe (WethAfter.cfg block) .exact
        ⟨.success,[],finalize (WethAfterEmptyMatch.exitWorld env after block),0,0⟩
    unfold WethBeforeEmptyMatch.exitWorld WethAfterEmptyMatch.exitWorld
    rw [nonceSame, keySame, allowSame]
    exact agreement
  exact old.refines new earlier cheaper effects oldFuel newFuel gas word

theorem refines (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after)
    (selected : Evm.shr 224 (readWord env.input 0) = 3573918927)
    (large : 228 ≤ (BitVec.ofNat 256 env.input.length).toNat)
    (zeroValue : env.value = 0)
    (ownerWidth : Evm.shr 160 (readWord env.input 4) = 0)
    (spenderWidth : Evm.shr 160 (readWord env.input 36) = 0)
    (vWidth : Evm.gt (readWord env.input 132) 255 = 0)
    (ordinary : Evm.iszero (Evm.or (Evm.xor (readWord env.input 36)
      180847076211518657644945212059388835) (Evm.iszero (Evm.not (readWord env.input 68)))) = 0)
    (timely : Evm.lt (readWord env.input 100) (environmentValue (cfg block) 66 0) = 0)
    (emptyBefore : (account before 1).code = []) (emptyAfter : (account after 1).code = [])
    (depth : env.depth < 1024) (writable : env.isStatic = false)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    EVM.State.equivalent (cfg block) (WethAfter.cfg block) .refine
      (execute (oldFuel+272) (cfg block) before {(frame WethBefore.code env 0 [] []) with gas})
      (execute (newFuel+262) (WethAfter.cfg block) after {(frame WethAfter.code env 0 [] []) with gas}) := by
  have shape := EVM.PermitRecovery.recovery_shape (WethBefore.payload env before block)
  rcases shape with empty | encoded
  · by_cases matchesOwner : Evm.sub (owner env) (WethBefore.hash5 env before block) = 0
    · exact acceptsEmpty env before after block related selected large zeroValue ownerWidth spenderWidth
        vWidth ordinary timely emptyBefore emptyAfter depth writable empty matchesOwner oldFuel newFuel gas word
    · simpa only [Nat.add_assoc] using
        WethRejection.rejectsEmpty env before after block related selected large zeroValue ownerWidth spenderWidth
          vWidth ordinary timely emptyBefore emptyAfter depth writable empty matchesOwner
          (oldFuel+15) (newFuel+16) gas word
  · let recoveredWord := WethBeforeWord.recoveredWord env before block
    change Precompiles.Signatures.recover (WethBefore.payload env before block) = wordBytes recoveredWord at encoded
    by_cases matchesOwner : Evm.sub (owner env) recoveredWord = 0
    · have wordMatches : owner env = recoveredWord := by
        have eq : owner env = 0#256 + recoveredWord := BitVec.sub_eq_iff_eq_add.mp matchesOwner
        simpa only [BitVec.zero_add] using eq
      rw [← wordMatches] at encoded
      exact WethPair.refines env before after block related selected large zeroValue ownerWidth spenderWidth
        vWidth ordinary timely emptyBefore emptyAfter depth writable encoded oldFuel newFuel gas word
    · simpa only [Nat.add_assoc] using
        WethRejection.rejectsWord env before after block related selected large zeroValue ownerWidth spenderWidth
          vWidth ordinary timely emptyBefore emptyAfter depth writable encoded matchesOwner
          (oldFuel+15) (newFuel+16) gas word

#print axioms acceptsEmpty
#print axioms refines
end WethRecoveryPair
