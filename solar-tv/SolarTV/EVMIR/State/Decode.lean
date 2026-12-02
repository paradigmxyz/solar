import SolarTV.EVMIR.State.Create

/-! Bytecode decoding for explicit-world execution. PUSH payload bytes are not
instructions or jump destinations. Availability and static prices are supplied
from the compiler's reflected opcode schema and bound into the proof input.
Pure instruction values use the separately tested word model. -/

namespace SolarTV.EVM.State
open EvmRules

def pureOp : Nat → Option EVM.Op
  | 0x01 => some .add | 0x02 => some .mul | 0x03 => some .sub
  | 0x04 => some .div | 0x05 => some .sdiv | 0x06 => some .mod | 0x07 => some .smod
  | 0x08 => some .addmod | 0x09 => some .mulmod | 0x0a => some .exp
  | 0x0b => some .signextend | 0x10 => some .lt | 0x11 => some .gt
  | 0x12 => some .slt | 0x13 => some .sgt | 0x14 => some .eq
  | 0x15 => some .iszero | 0x16 => some .and | 0x17 => some .or | 0x18 => some .xor
  | 0x19 => some .not | 0x1a => some .byte | 0x1b => some .shl | 0x1c => some .shr
  | 0x1d => some .sar | 0x1e => some .clz
  | _ => none

def pushWidth (opcode : Nat) : Nat :=
  if 0x60 ≤ opcode ∧ opcode ≤ 0x7f then opcode - 0x5f else 0

def isExtendedStack (opcode : Nat) : Bool :=
  0xe6 ≤ opcode && opcode ≤ 0xe8

/-- EIP-8024 stack depths are one-based for DUPN and denote the distance below
the top for SWAPN. EXCHANGE uses two distances below the top. -/
def extendedStackOp (opcode : Nat) (immediate : Byte) : Option EVM.Op :=
  let byte := immediate.toNat
  if opcode = 0xe8 then
    if 81 < byte && byte < 128 then none else
      let k := (immediate ^^^ 143).toNat
      let q := k / 16
      let r := k % 16
      let (first, second) := if q < r then (q + 1, r + 1) else (r + 1, 29 - q)
      some (.exchange (Fin.ofNat 32 first) (Fin.ofNat 32 second))
  else if 90 < byte && byte < 128 then none else
    let index := Fin.ofNat 256 ((immediate + 145).toNat - 1)
    if opcode = 0xe6 then some (.dup index)
    else if opcode = 0xe7 then some (.swap index)
    else none

-- EIP-8024 leaves the jump table unchanged. Its allowed immediates cannot
-- be JUMPDEST or PUSH1 through PUSH32.
def scanJumps : Nat → Nat → List Byte → List Nat
  | fuel+1, pc, byte :: rest =>
    let byte := byte.toNat
    let skip := pushWidth byte
    let remaining := scanJumps fuel (pc+1+skip) (rest.drop skip)
    if byte = 0x5b then pc :: remaining else remaining
  | _, _, _ => []

def jumpDestinations (fuel : Nat) (code : List Byte) (pc : Nat := 0) : List Nat :=
  scanJumps fuel pc (code.drop pc)

def validJump (code : List Byte) (target : Word) : Bool :=
  (jumpDestinations code.length code).contains target.toNat

def pushValue (code : List Byte) (pc count : Nat) : Word :=
  (readBytes code (pc + 1) count).foldl (fun value byte => (value <<< 8) ||| byte.setWidth 256) 0

/-- Fork-specific precompile activation, shared by decoding and execution. -/
def precompile (fork : Fork) (address : Address) : Bool :=
  let n := address.toNat
  (1 ≤ n && n ≤ 4) ||
    (fork.atLeast .byzantium && 5 ≤ n && n ≤ 8) ||
    (fork.atLeast .istanbul && n = 9) ||
    (fork.atLeast .cancun && n = 10) ||
    (fork.atLeast .prague && 11 ≤ n && n ≤ 17) ||
    (fork.atLeast .osaka && n = 256)

def dead (world : Journal) (address : Address) : Bool :=
  let a := account world address
  a.nonce == 0 && a.balance == 0 && a.code.isEmpty

end SolarTV.EVM.State
