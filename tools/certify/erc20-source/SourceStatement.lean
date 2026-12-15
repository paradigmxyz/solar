import ERC20Symbolic.SourceModel
import ERC20Symbolic.TokenTreeBehavior

namespace Certified.ERC20Symbolic.SourceProof

open SolarTV SolidCore.Refinement

def runs (caller gas sel : Nat) (args : List Nat) (st : List (Nat × Nat)) (obs : Observable) : Prop :=
  sourceResult caller sel args st = some obs ∧ agrees caller gas (abiCall sel args st) obs

def Transfer : Prop :=
  ∀ caller dst amount st gas, caller < 2^160 → caller ≠ selfAddress → dst < 2^160 →
    amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0xa9059cbb [dst, amount] st obs

def Approve : Prop :=
  ∀ caller spender amount st gas, caller < 2^160 → caller ≠ selfAddress → spender < 2^160 →
    amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0x095ea7b3 [spender, amount] st obs

def Mint : Prop :=
  ∀ caller account amount st gas, caller < 2^160 → caller ≠ selfAddress → account < 2^160 →
    amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0x40c10f19 [account, amount] st obs

def Burn : Prop :=
  ∀ caller account amount st gas, caller < 2^160 → caller ≠ selfAddress → account < 2^160 →
    amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0x9dc29fac [account, amount] st obs

def TransferFrom : Prop :=
  ∀ caller owner dst amount st gas, caller < 2^160 → caller ≠ selfAddress → owner < 2^160 →
    dst < 2^160 → amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0x23b872dd [owner, dst, amount] st obs

/-- The second call uses the first call's complete storage, including rollback on revert. -/
def ApproveThenTransferFrom : Prop :=
  ∀ owner spender dst limit amount st approveGas transferGas,
    owner < 2^160 → owner ≠ selfAddress → spender < 2^160 → spender ≠ selfAddress →
    dst < 2^160 → limit < 2^256 → amount < 2^256 → gasBound ≤ approveGas →
    gasBound ≤ transferGas →
    ∃ approved, runs owner approveGas 0x095ea7b3 [spender, limit] st approved ∧
      ∀ next, follows approved (abiCall 0x23b872dd [owner, dst, amount] next) →
        ∃ transferred, runs spender transferGas 0x23b872dd [owner, dst, amount] next transferred

def Statement : Prop :=
  runtime.data.toList.map UInt8.toNat = runtimeBytes ∧
    Transfer ∧ Approve ∧ TransferFrom ∧ Mint ∧ Burn ∧ ApproveThenTransferFrom ∧
      ApprovalFeedsTransfer

end Certified.ERC20Symbolic.SourceProof
