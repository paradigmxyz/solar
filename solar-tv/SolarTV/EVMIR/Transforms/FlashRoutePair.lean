import SolarTV.EVMIR.Transforms.FlashTokenPair
import SolarTV.EVMIR.Transforms.FlashCallbackPair

/-! Compose paired physical route segments, including a rewrite with
different instruction counts and prices. The final comparison derives
effect agreement and gas ordering from the composed certificate. -/

namespace SolarTV.EVM.FlashRoutePair
open EvmRules SolarTV.Execution EVM.State FallthroughPricing RelocatedPricing

structure Route (cfg : Config) (old new : CodeChunks)
    (world : Journal) (start : Frame) (left right : Nat) (initial : Addresses) (saving : Nat) where
  journal : Journal
  last : Frame
  oldEnd : Nat
  newEnd : Nat
  addresses : Addresses
  oldWork : Nat
  newWork : Nat
  oldDebit : Nat
  newDebit : Nat
  before : SuccessBudget.Path cfg world (relocate start old.bytes left) journal
    (relocate last old.bytes oldEnd) oldWork 0 oldDebit oldDebit
  after : SuccessBudget.Path cfg world (relocate (patch start initial) new.bytes right) journal
    (relocate (patch last addresses) new.bytes newEnd) newWork 0 newDebit newDebit
  saving_eq : newDebit + saving = oldDebit

namespace Route

def ofPair {cfg old new world start left right initial count}
    (pair : Pair cfg old new world start left right initial count) :
    Route cfg old new world start left right initial 0 :=
  ⟨pair.journal,pair.last,pair.oldEnd,pair.newEnd,pair.lastAddresses,count,count,
    pair.debit,pair.debit,.metered pair.before,.metered pair.after,rfl⟩

def append {cfg old new world start left right initial firstSaving nextSaving}
    (head : Route cfg old new world start left right initial firstSaving)
    (tail : Route cfg old new head.journal head.last head.oldEnd head.newEnd head.addresses nextSaving) :
    Route cfg old new world start left right initial (firstSaving+nextSaving) :=
  ⟨tail.journal,tail.last,tail.oldEnd,tail.newEnd,tail.addresses,
    head.oldWork+tail.oldWork,head.newWork+tail.newWork,
    head.oldDebit+tail.oldDebit,head.newDebit+tail.newDebit,
    head.before.appendExact tail.before,head.after.appendExact tail.after,
    by have first := head.saving_eq; have next := tail.saving_eq; omega⟩

theorem refines {cfg old new world start left right initial saving}
    (route : Route cfg old new world start left right initial saving)
    (oldStop : old.get? route.oldEnd = some 0) (newStop : new.get? route.newEnd = some 0)
    (schema : available cfg 0 = ⟨true,0,0,0,0⟩) (room : route.last.stack.length ≤ 1024)
    (newRoom : (patch route.last route.addresses).stack.length ≤ 1024)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    equivalent cfg cfg .refine
      (State.execute (oldFuel+(1+route.oldWork)) cfg world
        {relocate start old.bytes left with gas})
      (State.execute (newFuel+(1+route.newWork)) cfg world
        {relocate (patch start initial) new.bytes right with gas}) := by
  let before := relocate route.last old.bytes route.oldEnd
  let after := relocate (patch route.last route.addresses) new.bytes route.newEnd
  have original : before.code[before.pc]? = some 0 := by
    change old.bytes[route.oldEnd]? = some 0
    rwa [← CodeChunks.get_eq]
  have rewritten : after.code[after.pc]? = some 0 := by
    change new.bytes[route.newEnd]? = some 0
    rwa [← CodeChunks.get_eq]
  let oldExit : SuccessBudget.Exit cfg world (relocate start old.bytes left) :=
    ⟨route.journal,before,route.oldWork,0,route.oldDebit,route.oldDebit,route.before,
      FlashRepayment.stop cfg route.journal before original schema room⟩
  let newExit : SuccessBudget.Exit cfg world (relocate (patch start initial) new.bytes right) :=
    ⟨route.journal,after,route.newWork,0,route.newDebit,route.newDebit,route.after,
      FlashRepayment.stop cfg route.journal after rewritten schema newRoom⟩
  have cost := route.saving_eq
  have ordered : route.newDebit ≤ route.oldDebit := by omega
  exact oldExit.refines newExit ordered ordered rfl oldFuel newFuel gas word

end Route

structure Complete (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame) (saving : Nat) where
  route : Route cfg old new world start 0 0 [] saving
  oldStop : old.get? route.oldEnd = some 0
  newStop : new.get? route.newEnd = some 0
  room : route.last.stack.length ≤ 1024
  newRoom : (patch route.last route.addresses).stack.length ≤ 1024

theorem Complete.refines {cfg old new world start saving}
    (checked : Complete cfg old new world start saving)
    (schema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    equivalent cfg cfg .refine
      (State.execute (oldFuel+(1+checked.route.oldWork)) cfg world
        {relocate start old.bytes 0 with gas})
      (State.execute (newFuel+(1+checked.route.newWork)) cfg world
        {relocate start new.bytes 0 with gas}) :=
  checked.route.refines checked.oldStop checked.newStop schema checked.room checked.newRoom
    oldFuel newFuel gas word

end SolarTV.EVM.FlashRoutePair
