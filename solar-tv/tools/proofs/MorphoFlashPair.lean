import FlashMaskWindow
import FlashRouteCuts
import SolarTV.EVMIR.Transforms.FlashRoutePair
import SolarTV.EVMIR.Transforms.AbiRefinement

open EvmRules SolarTV SolarTV.Execution EVM.State EVM.State.RelocatedPricing
open EVM.State.FallthroughPricing EVM.FlashRoutePair EVM.FlashEntry MIR.CallHandoff
set_option maxRecDepth 32768
set_option maxHeartbeats 16000000
set_option Elab.async false
set_option linter.unusedSimpArgs false

namespace MorphoFlashPair

abbrev cfg := Before.tvWorldConfig
abbrev old := Before.code
abbrev new := After.code

def makeTokenSite (code : CodeChunks) (world : Journal) (frame : Frame) (pc : Nat)
    (request : Request) (tail : EVM.Stack)
    (shape : frame.stack = request.args ++ tail)
    (room : tail.length+6 < 1024) (depth : frame.environment.depth < 1024)
    (input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory)
    (output : expand frame.memory 0 0 = .ok frame.memory)
    (token : (destination request world).bytes = EVM.State.CallRefinement.returnTrueCode)
    (ordinary : precompile .cancun (request.destination.setWidth 160) = false) :
    Option {site : EVM.FlashRepayment.Site cfg world (relocate frame code.bytes pc) // site.request = request} :=
  if gasOp : code.get? pc = some 0x5a then
    if callOp : code.get? (pc+1) = some 0xf1 then
      if sizeOp : code.get? (pc+2) = some 0x3d then
        some ⟨{
          request, tail, fork := rfl, known := rfl
          gasSchema := by decide +kernel
          callSchema := by decide +kernel
          sizeSchema := by decide +kernel
          push := by decide +kernel
          zero := by decide +kernel
          store := by decide +kernel
          returnOp := by decide +kernel
          gasOp := by change code.bytes[pc]? = some 0x5a; rwa [← CodeChunks.get_eq]
          callOp := by change code.bytes[pc+1]? = some 0xf1; rwa [← CodeChunks.get_eq]
          sizeOp := by change code.bytes[pc+2]? = some 0x3d; rwa [← CodeChunks.get_eq]
          shape, room, depth, input, output, code := token, ordinary
        },rfl⟩
      else none
    else none
  else none

def tokenRoute (world : Journal) (frame : Frame) (left right : Nat) (addresses : Addresses) :
    Option (Route cfg old new world frame left right addresses 0) := do
  match started : frame.stack with
  | address::value::offset::size::outOffset::outSize::tail =>
    let request : Request := ⟨0,address,offset,size⟩
    let target := patch frame addresses
    let newTail := target.stack.drop 6
    let ending := addresses.map fun (i,w) => (i-5,w)
    let parent := EVM.FlashTokenPair.returned frame tail
    if shape : frame.stack = request.args ++ tail ∧
        target.stack = request.args ++ newTail ∧
        (patch parent ending).stack = 1 :: newTail then
      if room : tail.length+6 < 1024 ∧ newTail.length+6 < 1024 ∧ frame.environment.depth < 1024 then
        if localInput : (expand frame.memory offset.toNat size.toNat).toOption = some frame.memory then
          if localOutput : (expand frame.memory 0 0).toOption = some frame.memory then
            if allowed : precompile .cancun (address.setWidth 160) = false ∧
                (destination request world).bytes = EVM.State.CallRefinement.returnTrueCode then
              have data := patch_data frame addresses
              have inputAfter : expand target.memory offset.toNat size.toNat = .ok target.memory := by
                change expand (patch frame addresses).memory _ _ = .ok (patch frame addresses).memory
                rw [data.2.1]
                exact EVM.AbiRefinement.expanded localInput
              have outputAfter : expand target.memory 0 0 = .ok target.memory := by
                change expand (patch frame addresses).memory _ _ = .ok (patch frame addresses).memory
                rw [data.2.1]
                exact EVM.AbiRefinement.expanded localOutput
              have depthAfter : target.environment.depth < 1024 := by
                change (patch frame addresses).environment.depth < 1024
                rw [data.1]
                exact room.2.2
              match h₁ : makeTokenSite old world frame left request tail
                  shape.1 room.1 room.2.2 (EVM.AbiRefinement.expanded localInput)
                  (EVM.AbiRefinement.expanded localOutput) allowed.2 allowed.1 with
              | none => none
              | some site =>
                match h₂ : makeTokenSite new world target right request newTail
                    shape.2.1 room.2.1 depthAfter inputAfter outputAfter allowed.2 allowed.1 with
                | none => none
                | some newSite =>
                  let pair := EVM.FlashTokenPair.throughToken request tail newTail shape.1 shape.2.1 shape.2.2
                    site.val newSite.val site.property newSite.property
                  let price := 2+charge cfg request world+16
                  return ⟨entered request world,parent,left+2,right+2,ending,8,8,price,price,
                    pair.1,pair.2,rfl⟩
            else none
          else none
        else none
      else none
    else none
  | _ => none

def window (world : Journal) (frame : Frame) :
    Option (Route cfg old new world frame 6505 6336 [] 14) := do
  match shape : frame.stack with
  | dataStart::size::amount::tail =>
    if admissible : tail.length ≤ 1018 ∧ Evm.shr 160 (readWord frame.environment.input 4) = 0 ∧
        Evm.iszero amount = 0 then
      let last := {frame with stack := readWord frame.environment.input 4 :: dataStart :: size :: amount :: tail}
      have before := FlashMaskWindow.BeforeWindow.path frame.environment world frame.memory frame.returnData
        dataStart size amount tail frame.gas admissible.1 admissible.2.1 admissible.2.2
      have after := FlashMaskWindow.AfterWindow.path frame.environment world frame.memory frame.returnData
        dataStart size amount tail frame.gas admissible.1 admissible.2.1 admissible.2.2
      have reshape (code : CodeChunks) (pc : Nat) :
          relocate frame code.bytes pc = FlashMaskWindow.windowFrame code frame.environment pc
            (dataStart::size::amount::tail) frame.memory frame.returnData frame.gas := by
        simp only [relocate, FlashMaskWindow.windowFrame, shape]
      return ⟨world,last,6519,6344,[],11,6,39,25,
        .metered (by rw [reshape]; exact before),
        .metered (by
          change MeteredPrefix cfg world (relocate frame new.bytes 6336) _ _ _ _
          rw [reshape]
          exact after),by decide⟩
    else none
  | _ => none

def callbackTape := Tape.bind old new 6652 6477 64 6573 6398
theorem callbackBound : callbackTape.isSome = true := by decide +kernel

def callback (world : Journal) (start : Frame) :
    Option (Route cfg old new world start 6572 6397 [] 0) := do
  let checked ← (callbackTape.get callbackBound).replay cfg rfl world
    (EVM.FlashCallbackPair.probeFrame start start.gas) 0
  match shape : checked.last.stack with
  | amount::borrower::value::offset::size::outOffset::outSize::tail =>
    let request : Request := ⟨amount,borrower,offset,size⟩
    if layout : checked.lastSlot = 0 ∧ checked.last.stack = request.gas :: (request.args ++ tail) then
      if room : start.stack.length < 1024 ∧ tail.length ≤ 1017 ∧ checked.last.environment.depth < 1024 then
        if args : (expand checked.last.memory offset.toNat size.toNat).toOption = some checked.last.memory ∧
            (expand checked.last.memory 0 0).toOption = some checked.last.memory then
          if allowed : (destination request checked.journal).bytes = [0] ∧
              precompile .cancun (borrower.setWidth 160) = false then
            let limits := EVM.FlashCallbackPair.throughStop (oldSample := 6572) (newSample := 6397)
              checked layout.1 request tail rfl rfl (by decide +kernel) (by decide +kernel)
              (by decide +kernel) (by decide +kernel) (by decide +kernel) (by decide +kernel)
              (by decide +kernel) room.1 layout.2 room.2.1 room.2.2
              (EVM.AbiRefinement.expanded args.1) (EVM.AbiRefinement.expanded args.2) allowed.1 allowed.2
            let price := 2+(checked.debit+charge cfg request checked.journal)
            return ⟨entered request checked.journal,EVM.FlashCallbackPair.resumed checked.last tail,
              6653,6478,[],67,67,price,price,limits.1,limits.2,rfl⟩
          else none
        else none
      else none
    else none
  | _ => none

def certify (world : Journal) (start : Frame) : Option (Complete cfg old new world start 14) := do
  let head := Route.ofPair (← replay cfg old new rfl FlashRouteCuts.head world start 0 0 [])
  if aligned : head.oldEnd = 6505 ∧ head.newEnd = 6336 ∧ head.addresses = [] then
    let mask ← window head.journal head.last
    let changed := head.append (by simpa only [aligned.1,aligned.2.1,aligned.2.2] using mask)
    let prepared := changed.append (Route.ofPair (← replay cfg old new rfl FlashRouteCuts.setup
      changed.journal changed.last changed.oldEnd changed.newEnd changed.addresses))
    let transferred := prepared.append (← tokenRoute prepared.journal prepared.last
      prepared.oldEnd prepared.newEnd prepared.addresses)
    let sampled := transferred.append (Route.ofPair (← replay cfg old new rfl FlashRouteCuts.sample
      transferred.journal transferred.last transferred.oldEnd transferred.newEnd transferred.addresses))
    if sampleAt : sampled.oldEnd = 6572 ∧ sampled.newEnd = 6397 ∧ sampled.addresses = [] then
      let child ← callback sampled.journal sampled.last
      let returned := sampled.append (by simpa only [sampleAt.1,sampleAt.2.1,sampleAt.2.2] using child)
      let repay := returned.append (Route.ofPair (← replay cfg old new rfl FlashRouteCuts.repay
        returned.journal returned.last returned.oldEnd returned.newEnd returned.addresses))
      let repaid := repay.append (← tokenRoute repay.journal repay.last repay.oldEnd repay.newEnd repay.addresses)
      let done := repaid.append (Route.ofPair (← replay cfg old new rfl FlashRouteCuts.finish
        repaid.journal repaid.last repaid.oldEnd repaid.newEnd repaid.addresses))
      if valid : old.get? done.oldEnd = some 0 ∧ new.get? done.newEnd = some 0 ∧
          done.last.stack.length ≤ 1024 ∧ (patch done.last done.addresses).stack.length ≤ 1024 then
        return ⟨done,valid.1,valid.2.1,valid.2.2.1,valid.2.2.2⟩
      else none
    else none
  else none

theorem refines (world : Journal) (env : World.Environment) (asset : Address)
    (amount : Word) (payload : List Byte) (probe : Nat)
    (admitted : (certify world (abiFrame [] env asset amount payload probe)).isSome = true)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    let route := ((certify world (abiFrame [] env asset amount payload probe)).get admitted).route
    equivalent cfg cfg .refine
      (EVM.State.execute (oldFuel+(1+route.oldWork)) cfg world (abiFrame Before.image env asset amount payload gas))
      (EVM.State.execute (newFuel+(1+route.newWork)) cfg world (abiFrame After.image env asset amount payload gas)) :=
  ((certify world (abiFrame [] env asset amount payload probe)).get admitted).refines
    (by decide +kernel) oldFuel newFuel gas word

#print axioms refines
end MorphoFlashPair
