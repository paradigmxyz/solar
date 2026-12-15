import SolidCore.Refinement.Generic.RuntimeFrom
import WETHSymbolic.Statement

namespace Certified.WETHSymbolic.SourceProof

open SolidCore.Refinement.Generic

def mintSupplySlot : Nat := 96006856662521017420

def mintBalanceKey (dst : WExpr) : WExpr :=
  .wordHash (.bin .or (.bin .shl (.lit 96) dst) (.lit 2275545506))

def transferEventTopic : Nat :=
  100389287136786176327247604509743168900146139575972864366142685224231313322991

/-- The Solady WETH `_mint` assembly block: total supply and balance updates, the overflow
revert, and the transfer log. -/
def mintTree (dst amount : WExpr) : Tree :=
  let supply := Writes.read [] (.lit mintSupplySlot)
  let after := .bin .add supply amount
  let withSupply := Writes.set [] (.lit mintSupplySlot) after
  let slot := mintBalanceKey dst
  let stored := withSupply.set slot (.bin .add (withSupply.read slot) amount)
  .ite (.bin .lt after supply)
    (.halt false (litBytes 4 0xe5cfe957) [] [])
    (.halt true [] stored
      [⟨[.lit transferEventTopic, .lit 0, dst], wordOBytes amount⟩])

def depositRule : Tree :=
  paramGuards [] 0 (mintTree .caller .callValue)

end Certified.WETHSymbolic.SourceProof
