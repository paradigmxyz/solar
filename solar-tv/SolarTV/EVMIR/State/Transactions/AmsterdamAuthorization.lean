import SolarTV.EVMIR.State.Transactions.AmsterdamPricing
import SolarTV.EVMIR.State.Transactions.BlockAccess
import SolarTV.EVMIR.State.Transactions.SetCode

/-! EIP-7702 authorization application with the pinned Amsterdam tariffs.
The intrinsic fee covers the work for every tuple. Accepted authorities
debit execution and state at runtime before changing the account. -/

namespace SolarTV.EVM.Transaction.AmsterdamAuthorization
open EvmRules SolarTV.Execution EVM.State Reservoir

def intrinsicCost : Nat :=
  101 * 16 + 3000 + Amsterdam.coldAccessGas + 2 * Amsterdam.warmAccessGas

structure State where
  world : Journal
  meter : Meter
  written : List Address
  chargedDesignators : List Address
  accesses : List BlockAccess.Access

private def applyOne (chain : Word) (state : State) (auth : SetCode.Authorization) :
    Except (List BlockAccess.Access) State := do
  if !(auth.chain == 0 || auth.chain == chain) || auth.nonce ≥ 2^64 - 1 then return state
  let some address := SetCode.authority auth | return state
  let world := warmAddress state.world address
  let accesses : List BlockAccess.Access := ⟨address,none⟩ :: state.accesses
  let old := account world address
  if !SetCode.eligible .amsterdam old || old.nonce != auth.nonce then
    return {state with world,accesses}
  let existed := world.accounts.any (·.address == address)
  let original := world.original.find? (·.address == address)
  let originalDelegation := original.any fun entry =>
    (delegationTarget .amsterdam entry.code).isSome
  let netNew := auth.target != 0 && old.code.isEmpty && !originalDelegation &&
    !state.chargedDesignators.contains address
  let some meter := state.meter.spendState (if existed then 0 else Amsterdam.accountStateGas)
    | .error accesses
  let some meter := meter.spendExecution
    (if state.written.contains address then 0 else Amsterdam.accountWriteGas) | .error accesses
  let some meter := meter.spendState (if netNew then 23 * Amsterdam.stateByteGas else 0)
    | .error accesses
  let code := if auth.target == 0 then [] else [0xef,0x01,0x00] ++ addressBytes auth.target
  let world := putAccount world {old with nonce := old.nonce+1,code}
  return ⟨world,meter,address :: state.written,
    if netNew then address :: state.chargedDesignators else state.chargedDesignators,accesses⟩

def apply (chain : Word) (world : Journal) (meter : Meter) (signer destination : Address)
    (value : Word) (authorizations : List SetCode.Authorization) :
    Except (List BlockAccess.Access) (Journal × Meter × List BlockAccess.Access) := do
  let written := if value = 0 then [signer] else [signer,destination]
  let state ← authorizations.foldlM (applyOne chain) ⟨world,meter,written,[],[]⟩
  return (state.world,state.meter,state.accesses)

theorem empty (chain : Word) (world : Journal) (meter : Meter) (signer destination : Address)
    (value : Word) : apply chain world meter signer destination value [] = .ok (world,meter,[]) := rfl

end SolarTV.EVM.Transaction.AmsterdamAuthorization
