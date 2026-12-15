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

/-- Solady WETH's inherited ERC20 `transfer`: balance debit and credit in order, the
insufficient-balance revert, and the transfer log. -/
def transferTree (sender dst amount : WExpr) : Tree :=
  let fromSlot := mintBalanceKey sender
  let fromBalance := Writes.read [] fromSlot
  let debited := Writes.set [] fromSlot (.bin .sub fromBalance amount)
  let toSlot := mintBalanceKey dst
  let stored := debited.set toSlot (.bin .add (debited.read toSlot) amount)
  .ite (.bin .lt fromBalance amount)
    (.halt false (litBytes 4 0xf4d678b8) [] [])
    (.halt true (wordOBytes (.lit 1)) stored
      [⟨[.lit transferEventTopic, sender, dst], wordOBytes amount⟩])

def transferRule : Tree :=
  paramGuards [2^160 - 1, 2^256 - 1] 0 (transferTree .caller (.arg 0) (.arg 1))

end Certified.WETHSymbolic.SourceProof
