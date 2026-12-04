import SolidCore.Refinement.Generic.RuntimeFrom
import ERC20Symbolic.Statement

namespace Certified.ERC20Symbolic.SourceProof

open SolidCore.Refinement.Generic

def reject (code : Nat) (args : List WExpr) : Tree :=
  .halt false (litBytes 4 code ++ args.flatMap wordOBytes) [] []

def guardZero (w : WExpr) (code : Nat) (body : Tree) : Tree :=
  .ite (.bin .eq w (.lit 0)) (reject code [.lit 0]) body

def balanceKey (addr : WExpr) : WExpr := mkHash addr (.lit 0)

def approvalKey (owner spender : WExpr) : WExpr := mkHash spender (mkHash owner (.lit 1))

def approveTree (owner spender amount : WExpr) : Tree :=
  guardZero owner 0xe602df05 <| guardZero spender 0x94280d62 <|
    .halt true (wordOBytes (.lit 1)) (Writes.set [] (approvalKey owner spender) amount)
      [⟨[.lit 0x8c5be1e5ebec7d5bd14f71427d1e84f3dd0314c0f7b2291e5b200ac8c7c3b925,
         owner, spender], wordOBytes amount⟩]

def transferTree (writes : Writes) (sender dst amount : WExpr) : Tree :=
  let fromSlot := balanceKey sender
  let dstSlot := balanceKey dst
  let balance := writes.read fromSlot
  let debited := writes.set fromSlot (.bin .sub balance amount)
  let stored := debited.set dstSlot (.bin .add (debited.read dstSlot) amount)
  guardZero sender 0x96c6fd1e <| guardZero dst 0xec442f05 <|
    .ite (.bin .lt balance amount) (reject 0xe450d38c [sender, balance, amount])
      (.halt true (wordOBytes (.lit 1)) stored
        [⟨[.lit 0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
           sender, dst], wordOBytes amount⟩])

def delegatedTree (spender sender dst amount : WExpr) : Tree :=
  let slot := approvalKey sender spender
  let available := Writes.read [] slot
  .ite (.bin .eq available (.lit (wordSize - 1))) (transferTree [] sender dst amount)
    (.ite (.bin .lt available amount) (reject 0xfb8f41b2 [spender, available, amount])
      (guardZero sender 0xe602df05 <| guardZero spender 0x94280d62 <|
        transferTree (Writes.set [] slot (.bin .sub available amount)) sender dst amount))

def approveRule : Tree :=
  paramGuards [2^160 - 1, 2^256 - 1] 0 (approveTree .caller (.arg 0) (.arg 1))

def transferRule : Tree :=
  paramGuards [2^160 - 1, 2^256 - 1] 0 (transferTree [] .caller (.arg 0) (.arg 1))

def delegatedRule : Tree :=
  paramGuards [2^160 - 1, 2^160 - 1, 2^256 - 1] 0
    (delegatedTree .caller (.arg 0) (.arg 1) (.arg 2))

end Certified.ERC20Symbolic.SourceProof
