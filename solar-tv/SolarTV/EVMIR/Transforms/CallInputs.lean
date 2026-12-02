import SolarTV.EVMIR.Transforms.SymbolicPlacement

/-! Calldata names and unsigned bounds used by placement certificates.
Arithmetic is the EVM's word arithmetic. A bound for an affine address is
available only when addition cannot wrap at either end of the range. -/

namespace SolarTV.EVM.InternalCallLayout
open EvmRules SolarTV.Execution

inductive Atom where
  | literal (word : Word)
  | input (name : Nat)
  | offset (name : Nat) (delta : Word)
  deriving DecidableEq, Repr

def Atom.eval (inputs : Nat → Word) : Atom → Word
  | .literal word => word
  | .input name => inputs name
  | .offset name delta => inputs name + delta

def Atom.constant : Atom → Option Word
  | .literal word => some word
  | _ => none

def Atom.plus (left right : Atom) : Option Atom :=
  match left, right with
  | .literal a, .literal b => some (.literal (a + b))
  | .literal delta, .input name | .input name, .literal delta => some (.offset name delta)
  | .literal delta, .offset name old | .offset name old, .literal delta =>
    some (.offset name (old + delta))
  | _, _ => none

theorem Atom.plus_sound {left right result : Atom} (inputs : Nat → Word)
    (computed : left.plus right = some result) :
    result.eval inputs = Evm.add (left.eval inputs) (right.eval inputs) := by
  cases left <;> cases right <;> simp [Atom.plus] at computed
  all_goals
    subst result
    simp only [Atom.eval, Evm.add] <;> ac_rfl

structure WordRange where
  low : Nat
  high : Nat
  deriving DecidableEq

def WordRange.contains (range : WordRange) (value : Word) : Prop :=
  range.low ≤ value.toNat ∧ value.toNat ≤ range.high

structure CallInputs where
  /-- Bind an immediate calldata byte offset to a symbolic input name. -/
  calldata : List (Nat × Nat) := []
  bounds : List (Nat × WordRange) := []

def CallInputs.Valid (spec : CallInputs) (inputs : Nat → Word) (data : List Byte) : Prop :=
  (∀ pair ∈ spec.calldata, readWord data pair.1 = inputs pair.2) ∧
  (∀ pair ∈ spec.bounds, pair.2.contains (inputs pair.1))

theorem CallInputs.empty_valid (inputs : Nat → Word) (data : List Byte) :
    ({} : CallInputs).Valid inputs data := by
  simp [CallInputs.Valid]

def CallInputs.load (spec : CallInputs) (offset : Nat) : Option Atom :=
  (spec.calldata.find? (·.1 == offset)).map (fun pair => .input pair.2)

theorem CallInputs.load_sound {spec : CallInputs} {inputs : Nat → Word} {data : List Byte}
    (valid : spec.Valid inputs data) {offset : Nat} {result : Atom}
    (found : spec.load offset = some result) : readWord data offset = result.eval inputs := by
  unfold CallInputs.load at found
  cases picked : spec.calldata.find? (·.1 == offset) with
  | none => simp [picked] at found
  | some pair =>
    have same : pair.1 = offset := by simpa using List.find?_some picked
    have value := valid.1 pair (List.mem_of_find?_eq_some picked)
    simp only [picked, Option.map_some, Option.some.injEq] at found
    simpa only [← found, ← same, Atom.eval] using value

private def CallInputs.bound (spec : CallInputs) (name : Nat) : Option WordRange :=
  (spec.bounds.find? (·.1 == name)).map Prod.snd

private theorem CallInputs.bound_sound {spec : CallInputs} {inputs : Nat → Word} {data : List Byte}
    (valid : spec.Valid inputs data) {name : Nat} {range : WordRange}
    (found : spec.bound name = some range) : range.contains (inputs name) := by
  unfold CallInputs.bound at found
  cases picked : spec.bounds.find? (·.1 == name) with
  | none => simp [picked] at found
  | some pair =>
    have same : pair.1 = name := by simpa using List.find?_some picked
    have bounded := valid.2 pair (List.mem_of_find?_eq_some picked)
    simp only [picked, Option.map_some, Option.some.injEq] at found
    simpa only [← found, ← same] using bounded

def CallInputs.range (spec : CallInputs) : Atom → Option WordRange
  | .literal word => some ⟨word.toNat,word.toNat⟩
  | .input name => spec.bound name
  | .offset name delta => do
    let base ← spec.bound name
    if base.high + delta.toNat < 2^256 then
      some ⟨base.low + delta.toNat,base.high + delta.toNat⟩
    else none

theorem CallInputs.range_sound {spec : CallInputs} {inputs : Nat → Word} {data : List Byte}
    (valid : spec.Valid inputs data) {atom : Atom} {range : WordRange}
    (found : spec.range atom = some range) : range.contains (atom.eval inputs) := by
  cases atom with
  | literal word =>
    cases found
    simp [WordRange.contains, Atom.eval]
  | input name => exact spec.bound_sound valid found
  | offset name delta =>
    unfold CallInputs.range at found
    cases source : spec.bound name with
    | none => simp [source, Bind.bind, Option.bind] at found
    | some base =>
      simp only [source, Bind.bind, Option.bind] at found
      split at found
      · rename_i fits
        cases found
        have ⟨lower, upper⟩ := spec.bound_sound valid source
        simp only [WordRange.contains, Atom.eval]
        rw [BitVec.toNat_add_of_lt (by omega)]
        omega
      · contradiction

/-- Enclose every possible nonempty write using separately checked bounds
on the offset and width. The endpoint is a natural sum, as in the EVM
memory expansion, so overflowing a word cannot turn an overlap into a gap. -/
def CallInputs.writeWindow (spec : CallInputs) (offset width : Atom) :
    Option SymbolicPlacement.WriteWindow := do
  let address ← spec.range offset
  let size ← spec.range width
  return ⟨address.low,address.high + size.high⟩

theorem CallInputs.writeWindow_sound {spec : CallInputs} {inputs : Nat → Word}
    {data : List Byte} (valid : spec.Valid inputs data) {offset width : Atom}
    {window : SymbolicPlacement.WriteWindow} (known : spec.writeWindow offset width = some window) :
    window.start ≤ (offset.eval inputs).toNat ∧
      (offset.eval inputs).toNat + (width.eval inputs).toNat ≤ window.stop := by
  unfold CallInputs.writeWindow at known
  cases atAddress : spec.range offset with
  | none => simp [atAddress, Bind.bind, Option.bind] at known
  | some address =>
    cases atWidth : spec.range width with
    | none => simp [atAddress, atWidth, Bind.bind, Option.bind] at known
    | some size =>
      simp only [atAddress, atWidth, Bind.bind, Option.bind, Pure.pure, Option.some.injEq] at known
      subst window
      obtain ⟨lower,upper⟩ := spec.range_sound valid atAddress
      obtain ⟨_,sizeUpper⟩ := spec.range_sound valid atWidth
      exact ⟨lower,by dsimp; omega⟩

end SolarTV.EVM.InternalCallLayout
