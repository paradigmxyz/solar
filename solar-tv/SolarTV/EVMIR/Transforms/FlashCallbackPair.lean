import SolarTV.EVMIR.State.FallthroughPricing
import SolarTV.EVMIR.Transforms.SuccessBudget

/-! Compare both physical callback routes from the GAS boundary through
the return of the STOP borrower. The caller samples its actual remaining
balance on each image. The metered prefix retains a common continuation
with one distinguished request word. -/

namespace SolarTV.EVM.FlashCallbackPair
open EvmRules SolarTV.Execution State FallthroughPricing MIR.CallHandoff

def probeFrame (start : Frame) (probe : Nat) : Frame :=
  {start with stack := 0 :: start.stack, gas := probe}

def resumed (frame : Frame) (tail : Stack) : Frame :=
  {frame with stack := 1 :: tail, returnData := []}

private theorem onImage (cfg : Config) (world live : Journal)
    (start last : Frame) (code : CodeChunks) (samplePc callPc count debit probe : Nat)
    (path : ∀ word, MeteredPrefix cfg world
      (relocate (SlotCarry.replace (probeFrame start probe) 0 word) code.bytes (samplePc+1))
      live (relocate (SlotCarry.replace last 0 word) code.bytes callPc) count debit)
    (request : Request) (tail : Stack)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (stopSchema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (sample : code.get? samplePc = some 0x5a) (call : code.get? callPc = some 0xf1)
    (sampleRoom : start.stack.length < 1024)
    (shape : last.stack = request.gas :: (request.args ++ tail))
    (room : tail.length ≤ 1017) (depth : last.environment.depth < 1024)
    (input : expand last.memory request.offset.toNat request.length.toNat = .ok last.memory)
    (output : expand last.memory 0 0 = .ok last.memory)
    (child : (destination request live).bytes = [0])
    (ordinary : precompile cfg.fork (request.destination.setWidth 160) = false) :
    let cost := 2+(debit+charge cfg request live)
    SuccessBudget.Path cfg world (relocate start code.bytes samplePc) (entered request live)
      (relocate (resumed last tail) code.bytes (callPc+1)) (count+2+1) 0 cost cost := by
  have gasOp : code.bytes[samplePc]? = some 0x5a := by rwa [← CodeChunks.get_eq]
  have callOp : code.bytes[callPc]? = some 0xf1 := by rwa [← CodeChunks.get_eq]
  dsimp only
  refine SuccessBudget.Path.afterSample (f := relocate start code.bytes samplePc)
    (work := count+2) (minimum := debit+charge cfg request live)
    (debit := debit+charge cfg request live) probe gasOp gasSchema sampleRoom ?_
  intro sampleWord
  have borrower : SuccessBudget.Path cfg live
      (relocate (SlotCarry.replace last 0 sampleWord) code.bytes callPc)
      (entered request live) (relocate (resumed last tail) code.bytes (callPc+1))
      2 0 (charge cfg request live) (charge cfg request live) := by
    apply SuccessBudget.Path.exactDebit
    intro gas word
    exact FlashEntry.Segment.borrower cfg live
      (relocate (SlotCarry.replace last 0 sampleWord) code.bytes callPc)
      {request with gas := sampleWord} tail gas word fork known callSchema stopSchema callOp
      (by simp only [relocate,SlotCarry.replace,shape,List.set_cons_zero,Request.args]) room depth input output child ordinary
  simpa only [relocate, probeFrame, SlotCarry.replace, List.set_cons_zero] using
    (SuccessBudget.Path.metered (path sampleWord)).appendExact borrower

/-- Both emitted prefixes can share their non-GAS state and price. Each
image independently samples its physical balance and runs the borrower. -/
theorem throughStop {cfg : Config} {old new : CodeChunks} {world : Journal}
    {start : Frame} {probe oldSample newSample oldCall newCall count : Nat}
    (checked : FallthroughPricing.Prefix cfg old new world (probeFrame start probe)
      (oldSample+1) (newSample+1) oldCall newCall count 0)
    (top : checked.lastSlot = 0)
    (request : Request) (tail : Stack)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (stopSchema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (oldGas : old.get? oldSample = some 0x5a) (newGas : new.get? newSample = some 0x5a)
    (oldOp : old.get? oldCall = some 0xf1) (newOp : new.get? newCall = some 0xf1)
    (sampleRoom : start.stack.length < 1024)
    (shape : checked.last.stack = request.gas :: (request.args ++ tail))
    (room : tail.length ≤ 1017) (depth : checked.last.environment.depth < 1024)
    (input : expand checked.last.memory request.offset.toNat request.length.toNat = .ok checked.last.memory)
    (output : expand checked.last.memory 0 0 = .ok checked.last.memory)
    (child : (destination request checked.journal).bytes = [0])
    (ordinary : precompile cfg.fork (request.destination.setWidth 160) = false) :
    let callWorld := entered request checked.journal
    let returned := resumed checked.last tail
    let cost := 2+(checked.debit+charge cfg request checked.journal)
    SuccessBudget.Path cfg world (relocate start old.bytes oldSample) callWorld
        (relocate returned old.bytes (oldCall+1)) (count+2+1) 0 cost cost ∧
    SuccessBudget.Path cfg world (relocate start new.bytes newSample) callWorld
        (relocate returned new.bytes (newCall+1)) (count+2+1) 0 cost cost := by
  have before := checked.before
  have after := checked.after
  rw [top] at before after
  exact ⟨onImage cfg world checked.journal start checked.last old oldSample oldCall count checked.debit
      probe before request tail fork known gasSchema callSchema stopSchema oldGas oldOp sampleRoom
      shape room depth input output child ordinary,
    onImage cfg world checked.journal start checked.last new newSample newCall count checked.debit
      probe after request tail fork known gasSchema callSchema stopSchema newGas newOp sampleRoom
      shape room depth input output child ordinary⟩

end SolarTV.EVM.FlashCallbackPair
