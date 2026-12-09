import SolarTV.EVMIR.State.RelocatedPricing
import SolarTV.EVMIR.Transforms.SuccessBudget

/-! Use one return-true policy at both physical token call sites. Physical
return words can differ in the suspended caller, while the request, paid
continuation and journal effects are shared. -/

namespace SolarTV.EVM.FlashTokenPair
open EvmRules SolarTV.Execution EVM.State MIR.CallHandoff
open FallthroughPricing RelocatedPricing

def returned (start : Frame) (tail : Stack) : Frame :=
  {start with stack := 1 :: tail, returnData := wordBytes 1}

theorem throughToken {cfg : Config} {old new : CodeChunks} {world : Journal}
    {frame : Frame} {left right : Nat} {before after : Addresses}
    (request : Request) (tail newTail : Stack)
    (sourceShape : frame.stack = request.args ++ tail)
    (targetShape : (patch frame before).stack = request.args ++ newTail)
    (resumedShape : (patch (returned frame tail) after).stack = 1 :: newTail)
    (oldSite : FlashRepayment.Site cfg world (relocate frame old.bytes left))
    (newSite : FlashRepayment.Site cfg world (relocate (patch frame before) new.bytes right))
    (oldRequest : oldSite.request = request) (newRequest : newSite.request = request) :
    let live := entered request world
    let parent := returned frame tail
    let cost := 2+charge cfg request world+16
    SuccessBudget.Path cfg world (relocate frame old.bytes left)
      live (relocate parent old.bytes (left+2)) 8 0 cost cost ∧
    SuccessBudget.Path cfg world (relocate (patch frame before) new.bytes right)
      live (relocate (patch parent after) new.bytes (right+2)) 8 0 cost cost := by
  have oldTail : oldSite.tail = tail := by
    have shape := oldSite.shape
    change frame.stack = oldSite.request.args ++ oldSite.tail at shape
    rw [sourceShape,oldRequest] at shape
    exact (List.append_cancel_left shape).symm
  have otherTail : newSite.tail = newTail := by
    have shape := newSite.shape
    change (patch frame before).stack = newSite.request.args ++ newSite.tail at shape
    rw [targetShape,newRequest] at shape
    exact (List.append_cancel_left shape).symm
  have oldReturn : oldSite.returned = relocate (returned frame tail) old.bytes (left+2) := by
    simp only [FlashRepayment.Site.returned,oldTail,returned,relocate]
  have otherReturn : newSite.returned = relocate (patch (returned frame tail) after) new.bytes (right+2) := by
    rcases patch_data frame before with ⟨env₁,mem₁,_,gas₁⟩
    rcases patch_data (returned frame tail) after with ⟨env₂,mem₂,ret₂,gas₂⟩
    simp only [FlashRepayment.Site.returned,otherTail,relocate,resumedShape,
      env₁,mem₁,gas₁,env₂,mem₂,ret₂,gas₂] <;> rfl
  dsimp only
  constructor <;> apply SuccessBudget.Path.exactDebit <;> intro gas word
  · simpa only [FlashRepayment.Site.debit,oldRequest,oldReturn] using
      (FlashEntry.Segment.token oldSite word)
  · simpa only [FlashRepayment.Site.debit,newRequest,otherReturn] using
      (FlashEntry.Segment.token newSite word)

end SolarTV.EVM.FlashTokenPair
