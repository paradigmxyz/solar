import SolarTV.MIR.State.Prefix
import SolarTV.EVMIR.State.MeteredPrefix

/-! Compose exact MIR and bytecode cuts across internal calls. A contract
may describe a different activation at every depth. Its rank proves the
induction is well-founded, independently of model work and EVM gas. -/

namespace SolarTV.MIR.InternalCallComposition
open EvmRules SolarTV.Execution

/-- An unsigned rank decreases by one when the recursive guard excludes zero. -/
theorem unitRankDecreases (word : Word) (nonzero : word ≠ 0#256) :
    (word - 1).toNat < word.toNat := by
  have positive : 0 < word.toNat := by
    by_cases zero : word.toNat = 0
    · exact False.elim (nonzero (BitVec.eq_of_toNat_eq zero))
    · omega
  have enough : (1 : Word) ≤ word := by
    change 1 ≤ word.toNat
    omega
  rw [BitVec.toNat_sub_of_le enough]
  have one : (1 : Word).toNat = 1 := rfl
  omega

structure Cut where
  mir : MIR.State.Machine
  physical : EVM.State.Frame

structure Cost where
  mirWork : Nat
  steps : Nat
  gas : Nat

def Cost.add (left right : Cost) : Cost :=
  ⟨left.mirWork + right.mirWork, left.steps + right.steps, left.gas + right.gas⟩

structure Segment (mirCfg : MIR.State.Config) (functions : MIR.State.Functions)
    (evmCfg : EVM.State.Config) (first last : Cut) (cost : Cost) : Prop where
  mir : MIR.State.Prefix mirCfg functions first.mir last.mir cost.mirWork
  physical : EVM.State.MeteredPrefix evmCfg first.mir.frame.world first.physical
    last.mir.frame.world last.physical cost.steps cost.gas

theorem Segment.append {mirCfg functions evmCfg first middle last left right}
    (before : Segment mirCfg functions evmCfg first middle left)
    (after : Segment mirCfg functions evmCfg middle last right) :
    Segment mirCfg functions evmCfg first last (left.add right) := by
  refine ⟨?_,before.physical.append after.physical⟩
  have joined {a b c : MIR.State.Machine} {n m : Nat}
      (head : MIR.State.Prefix mirCfg functions a b n)
      (tail : MIR.State.Prefix mirCfg functions b c m) :
      MIR.State.Prefix mirCfg functions a c (n+m) := by
    induction head with
    | done => simpa using tail
    | @step before after reached extra rest checked _ ih =>
      simpa only [Nat.add_assoc, Nat.add_left_comm, Nat.add_comm] using
        MIR.State.Prefix.step checked (ih tail)
  exact joined before.mir after.mir

structure Contract (Input : Type) where
  rank : Input → Nat
  enter : Input → Cut
  leave : Input → Cut
  cost : Input → Cost

/-- A checked body may contain any sequence of calls to smaller activations.
The callee's exact returned cut becomes the entry to the continuation. -/
inductive Body (mirCfg : MIR.State.Config) (functions : MIR.State.Functions)
    (evmCfg : EVM.State.Config) {Input : Type} (contract : Contract Input) (parentRank : Nat) :
    Cut → Cut → Cost → Prop where
  | straight {first last cost} : Segment mirCfg functions evmCfg first last cost →
      Body mirCfg functions evmCfg contract parentRank first last cost
  | call {first last head tail child} : contract.rank child < parentRank →
      Segment mirCfg functions evmCfg first (contract.enter child) head →
      Body mirCfg functions evmCfg contract parentRank (contract.leave child) last tail →
      Body mirCfg functions evmCfg contract parentRank first last
        (head.add ((contract.cost child).add tail))

private theorem Body.segment {mirCfg functions evmCfg Input} {contract : Contract Input}
    {rank first last cost} (body : Body mirCfg functions evmCfg contract rank first last cost)
    (recurse : ∀ child, contract.rank child < rank →
      Segment mirCfg functions evmCfg (contract.enter child) (contract.leave child)
        (contract.cost child)) : Segment mirCfg functions evmCfg first last cost := by
  induction body with
  | straight segment => exact segment
  | call smaller enter _ resume => exact enter.append ((recurse _ smaller).append resume)

/-- The call tree is justified by a decreasing measure, so inputs and saved
caller frames need never repeat. One contract can index multiple callees. -/
theorem compose {mirCfg functions evmCfg Input} (contract : Contract Input)
    (body : ∀ input, Body mirCfg functions evmCfg contract (contract.rank input)
      (contract.enter input) (contract.leave input) (contract.cost input)) (input : Input) :
    Segment mirCfg functions evmCfg (contract.enter input) (contract.leave input)
      (contract.cost input) := by
  generalize h : contract.rank input = rank
  induction rank using Nat.strongRecOn generalizing input with
  | ind rank ih =>
    apply (body input).segment
    intro child smaller
    exact ih (contract.rank child) (h ▸ smaller) child rfl

end SolarTV.MIR.InternalCallComposition
