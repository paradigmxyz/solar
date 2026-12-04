import SolarTV.MIR.State.IR

/-! Check an emitted image against ordinary scheduled EVM IR. Labels that
are referenced emit JUMPDESTs. Label PUSH widths are derived by relaxation
from zero widths. The checker admits no data, fixed-width tables or linker
relocations in this fragment. -/

namespace SolarTV.EVM.ArtifactLayout
open EvmRules SolarTV.Execution

inductive Part where
  | label (id : Nat)
  | opcode (byte : Byte)
  | literal (value : Word)
  | address (id : Nat)

abbrev Offsets := List (Nat × Nat)

def lookup (offsets : Offsets) (id : Nat) : Option Nat :=
  (offsets.find? (·.1 == id)).map Prod.snd

private def targets (parts : List Part) : List Nat :=
  parts.filterMap fun | .address id => some id | _ => none

private def width (value : Nat) : Nat :=
  if value = 0 then 0 else value.log2 / 8 + 1

private def positions (referenced : List Nat) (previous : Offsets) : List Part → Nat → Offsets
  | [], _ => []
  | .label id :: rest, pc =>
    (id, pc) :: positions referenced previous rest (pc + if referenced.contains id then 1 else 0)
  | .opcode _ :: rest, pc => positions referenced previous rest (pc + 1)
  | .literal value :: rest, pc => positions referenced previous rest (pc + 1 + width value.toNat)
  | .address id :: rest, pc =>
    positions referenced previous rest (pc + 1 + width ((lookup previous id).getD 0))

private def settle (parts : List Part) (referenced : List Nat) : Nat → Offsets → Option Offsets
  | 0, _ => none
  | fuel + 1, previous =>
    let next := positions referenced previous parts 0
    if next == previous then some next else settle parts referenced fuel next

private def push (value : Nat) : List Byte :=
  let count := width value
  BitVec.ofNat 8 (0x5f + count) :: (List.range count).reverse.map
    (fun byte => BitVec.ofNat 8 (value >>> (8 * byte)))

private def emit (referenced : List Nat) (offsets : Offsets) : Part → Option (List Byte)
  | .label id => some (if referenced.contains id then [0x5b] else [])
  | .opcode byte => some [byte]
  | .literal value => some (push value.toNat)
  | .address id => push <$> lookup offsets id

def assemble (parts : List Part) : Option (List Byte × Offsets) := do
  let referenced := targets parts
  let offsets ← settle parts referenced (parts.length + 2) []
  if (offsets.map Prod.fst).Nodup then
    return ((← parts.mapM (emit referenced offsets)).flatten, offsets)
  else none

private def readPush (code : List Byte) : Option (Nat × List Byte) := do
  let opcode :: rest := code | none
  let count := opcode.toNat - 0x5f
  if opcode.toNat < 0x5f || 32 < count || rest.length < count then none else
    return ((rest.take count).foldl (fun n byte => n * 256 + byte.toNat) 0, rest.drop count)

private def readCases : Nat → List Byte → Option (List (Nat × Nat))
  | 0, _ => none
  | fuel + 1, 0x80 :: bytes => do
    let (selector, 0x14 :: rest) ← readPush bytes | none
    let (target, 0x57 :: next) ← readPush rest | none
    return (selector, target) :: (← readCases fuel next)
  | _ + 1, 0x5f :: 0x5f :: 0xfd :: _ => some []
  | _ + 1, _ => none

/-- Decode the complete linear selector chain and its revert default. -/
def abiCases (code : List Byte) : Option (List (Nat × Nat)) :=
  match code with
  | 0x5f :: 0x35 :: 0x60 :: 0xe0 :: 0x1c :: rest => readCases code.length rest
  | _ => none

/-- Read the selector constants and actual tail-call targets of a lowered ABI
dispatcher. The enclosing execution proof establishes the taken routes. -/
def mirCases (functions : MIR.State.Functions) (entry : Nat) : Option (List (Nat × Nat)) := do
  let (_, body) ← functions.find? (·.1 == entry)
  let first ← body.blocks.head?
  let .switch _ _ cases := first.terminator | none
  cases.mapM fun (operand, block) => do
    let .constant value := operand.atom | none
    let reached ← body.blocks[block]?
    let .tailCall callee [] := reached.terminator | none
    return (value.word.toNat, callee)

-- Widening the address push moves its own forward target by two bytes.
example : assemble (.address 0 :: List.replicate 255 (.opcode 0xfe) ++ [.label 0]) =
    some ([0x61, 0x01, 0x02] ++ List.replicate 255 0xfe ++ [0x5b], [(0, 258)]) := by
  decide +kernel

end SolarTV.EVM.ArtifactLayout
