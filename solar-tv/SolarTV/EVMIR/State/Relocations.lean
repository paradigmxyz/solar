import SolarTV.EVMIR.State.CodeChunks

/-! Check emitted operand ranges before using their values as layout evidence.
Decoding the prefix rules out treating bytes inside another PUSH as opcodes.
A linked image may replace the recorded payloads without moving instructions. -/

namespace SolarTV.EVM.State.Relocations
open EvmRules SolarTV.Execution

structure Site where
  offset : Nat
  width : Nat
  deriving DecidableEq

def Site.pc (site : Site) : Nat := site.offset - 1

def Site.inPayload (site : Site) (index : Nat) : Bool :=
  decide (site.offset ≤ index ∧ index < site.offset + site.width)

def Site.valid (site : Site) (code : List Byte) : Bool :=
  decide (0 < site.offset ∧ 0 < site.width ∧ site.width ≤ 32 ∧ site.offset + site.width ≤ code.length) &&
    instructionBoundary code site.pc &&
    code[site.pc]? == some (BitVec.ofNat 8 (95 + site.width))

def Site.read (site : Site) (code : List Byte) : Option Word :=
  if site.valid code then some (pushValue code site.pc site.width) else none

theorem Site.read_eq {site : Site} {code : List Byte} {word : Word}
    (checked : site.read code = some word) :
    site.valid code = true ∧ pushValue code site.pc site.width = word := by
  unfold Site.read at checked
  split at checked
  · exact ⟨by assumption, Option.some.inj checked⟩
  · contradiction

def checkRelocations (template linked : List Byte) (sites : List (Site × Word)) : Bool :=
  decide (template.length = linked.length) &&
    decide ((sites.map Prod.fst).Nodup) &&
    sites.all (fun (site, value) => site.valid template && site.read linked == some value) &&
    (List.zip template linked).zipIdx.all (fun ((initial, final), index) =>
      sites.any (fun (site, _) => site.inPayload index) || initial == final)

theorem matchedOperand {template linked : List Byte} {sites : List (Site × Word)}
    (checked : checkRelocations template linked sites = true)
    {site : Site} {value : Word} (member : (site,value) ∈ sites) :
    Site.valid site template = true ∧ Site.valid site linked = true ∧
      pushValue linked site.pc site.width = value := by
  simp only [checkRelocations, Bool.and_eq_true] at checked
  have found := List.all_eq_true.mp checked.1.2 _ member
  simp only [Bool.and_eq_true, beq_iff_eq] at found
  exact ⟨found.1, Site.read_eq found.2⟩

end SolarTV.EVM.State.Relocations
