import WethBefore
import WethAfter

open SolarTV EvmRules Execution EVM.State EVM.ERC20Layout
set_option maxRecDepth 10000
set_option maxHeartbeats 5000000
set_option Elab.async false

namespace WethPair
open EVM.PermitRefinement
open WethBefore (cfg owner spender amount)

theorem readSame (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after) :
    readSlot before env.address (WethBefore.hash2 env before block) =
      readSlot after env.address (WethAfter.hash2 env after block) := by
  rw [← readSlot_erased (cfg block).root, related, readSlot_erased] <;> rfl

theorem recoveryDigest (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after) :
    WethBefore.hash5 env before block = WethAfter.hash5 env after block := by
  unfold WethBefore.hash5 WethAfter.hash5 WethBefore.hash4 WethAfter.hash4
  rw [readSame env before after block related] <;> rfl

theorem recoveryPayload (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after) :
    WethBefore.payload env before block = WethAfter.payload env after block := by
  unfold WethBefore.payload WethAfter.payload
  rw [recoveryDigest env before after block related] <;> rfl

theorem warmed (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after) :
    eraseRoot (cfg block).root (WethBefore.recoveryWorld env before block) =
      eraseRoot (cfg block).root (WethAfter.recoveryWorld env after block) := by
  have key : WethBefore.hash2 env before block = WethAfter.hash2 env after block := rfl
  simp only [WethBefore.recoveryWorld, WethAfter.recoveryWorld, warmSlot_erased, related, key]

theorem sameReadPrice (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after) :
    loadPrice (WethAfter.cfg block) after env.address (WethAfter.hash2 env after block) =
      loadPrice (cfg block) before env.address (WethBefore.hash2 env before block) := by
  rw [← loadPrice_erased (WethAfter.cfg block)]
  change loadPrice (cfg block) (eraseRoot (cfg block).root after) env.address
    (WethBefore.hash2 env before block) = _
  rw [← related,loadPrice_erased]

theorem sameRecoveryDebit (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after)
    (emptyBefore : (account before 1).code = []) (emptyAfter : (account after 1).code = [])
    (depth : env.depth < 1024) :
    WethBefore.recoveryDebit env before block emptyBefore depth =
      WethAfter.recoveryDebit env after block emptyAfter depth := by
  have access := congrArg Journal.warmAddresses (warmed env before after block related)
  change (WethBefore.recoveryWorld env before block).warmAddresses =
    (WethAfter.recoveryWorld env after block).warmAddresses at access
  simp only [WethBefore.recoveryDebit,WethAfter.recoveryDebit,
    EVM.PermitRecovery.Site.fee,callBoundaryCharge,access] <;> rfl

theorem budgetOrder (env : World.Environment) (before after : Journal) (block : Execution.Block)
    (related : eraseRoot (cfg block).root before = eraseRoot (cfg block).root after)
    (fee nonce allowance : Nat) :
    (WethAfter.ordinaryCosts env after block).minimum fee nonce allowance ≤
      (WethBefore.ordinaryCosts env before block).minimum fee nonce allowance ∧
    (WethAfter.ordinaryCosts env after block).debit fee nonce allowance ≤
      (WethBefore.ordinaryCosts env before block).debit fee nonce allowance := by
  have quote := sameReadPrice env before after block related
  apply bounds _ _ ?_ ?_ ?_ ?_ fee nonce allowance
  all_goals
    simp only [WethBefore.ordinaryCosts,WethAfter.ordinaryCosts,
      WethBefore.toRecoveryDebit,WethAfter.toRecoveryDebit,WethBefore.toNonceDebit,WethAfter.toNonceDebit,
      WethBefore.toAllowanceDebit,WethAfter.toAllowanceDebit,WethBefore.toStopDebit,WethAfter.toStopDebit,
      quote]
    omega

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
    (recovered : Precompiles.Signatures.recover (WethBefore.payload env before block) = wordBytes (owner env))
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    EVM.State.equivalent (cfg block) (WethAfter.cfg block) .refine
      (execute (oldFuel+272) (cfg block) before {(frame WethBefore.code env 0 [] []) with gas})
      (execute (newFuel+262) (WethAfter.cfg block) after {(frame WethAfter.code env 0 [] []) with gas}) := by
  have recoveredAfter : Precompiles.Signatures.recover (WethAfter.payload env after block) =
      wordBytes (WethAfter.owner env) := by
    rw [← recoveryPayload env before after block related]
    exact recovered
  let old := WethBefore.success env before block selected large zeroValue ownerWidth spenderWidth
    vWidth ordinary timely emptyBefore depth writable recovered
  let new := WethAfter.success env after block selected large zeroValue ownerWidth spenderWidth
    vWidth ordinary timely emptyAfter depth writable recoveredAfter
  let key := WethBefore.hash2 env before block
  let allowanceKey := WethBefore.hash6 env before block
  let nonce := Evm.add 1 (readSlot before env.address key)
  have keySame : WethAfter.hash2 env after block = key := rfl
  have allowSame : WethAfter.hash6 env after block = allowanceKey := rfl
  have nonceSame : Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1 = nonce := by
    rw [← readSame env before after block related]
    exact BitVec.add_comm _ _
  have warm := warmed env before after block related
  let paidOld := warmAddress (WethBefore.recoveryWorld env before block) 1
  let paidNew := warmAddress (WethAfter.recoveryWorld env after block) 1
  have paid : eraseRoot (cfg block).root paidOld = eraseRoot (cfg block).root paidNew := by
    exact congrArg (fun world => warmAddress world 1) warm
  have recoveryFee := sameRecoveryDebit env before after block related emptyBefore emptyAfter depth
  obtain ⟨noncePrice, allowancePrice⟩ := prices (cfg block) env.address key nonce allowanceKey
    (amount env) paidOld paidNew paid
  have price1 : WethBefore.nonceDebit env before block writable =
      WethAfter.nonceDebit env after block writable := by
    change _ = (storePrice (cfg block) paidNew env.address (WethAfter.hash2 env after block)
      (Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1)).gas
    rw [nonceSame, keySame]
    exact congrArg Storage.Price.gas noncePrice
  have price2 : WethBefore.allowanceDebit env before block writable =
      WethAfter.allowanceDebit env after block writable := by
    change _ = (storePrice (cfg block)
      (storeSlot (cfg block) paidNew env.address (WethAfter.hash2 env after block)
        (Evm.add (readSlot after env.address (WethAfter.hash2 env after block)) 1))
      env.address (WethAfter.hash6 env after block) (amount env)).gas
    rw [allowSame,nonceSame,keySame]
    exact congrArg Storage.Price.gas allowancePrice
  have ordinaryBounds := budgetOrder env before after block related
    (WethBefore.recoveryDebit env before block emptyBefore depth)
    (WethBefore.nonceDebit env before block writable) (WethBefore.allowanceDebit env before block writable)
  have earlier : new.minimum ≤ old.minimum := by
    simpa only [new,old,WethBefore.success,WethAfter.success,← recoveryFee,← price1,← price2] using ordinaryBounds.1
  have cheaper : new.debit ≤ old.debit := by
    simpa only [new,old,WethBefore.success,WethAfter.success,← recoveryFee,← price1,← price2] using ordinaryBounds.2
  have effects : observe (cfg block) .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
      observe (WethAfter.cfg block) .exact ⟨.success,[],finalize new.lastWorld,0,0⟩ := by
    have agreement := settled (cfg block) env.address key nonce allowanceKey (amount env)
      [63486140976153616755203102783360879283472101686154884697241723088393386309925,owner env,spender env]
      (wordBytes (amount env)) (WethBefore.recoveryWorld env before block)
      (WethAfter.recoveryWorld env after block) warm
    change observe (cfg block) .exact
        ⟨.success,[],finalize (WethBefore.exitWorld env before block),0,0⟩ =
      observe (WethAfter.cfg block) .exact
        ⟨.success,[],finalize (WethAfter.exitWorld env after block),0,0⟩
    unfold WethBefore.exitWorld WethAfter.exitWorld
    rw [nonceSame, keySame, allowSame]
    exact agreement
  exact old.refines new earlier cheaper effects oldFuel newFuel gas word

#print axioms recoveryPayload
#print axioms refines
end WethPair
