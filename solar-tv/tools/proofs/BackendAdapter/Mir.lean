import BackendAdapter.Bytes

/-! Translate the operand and control-flow fragment used by the ABI fixtures.
Each fixture checks its translated module against the independently imported
first lowered MIR table, then proves execution in solidity-lean's module layer. -/
namespace BackendAdapter
open EthLib.Base
open EthLib.Execution.Evm
set_option autoImplicit false

namespace Mir
open SolarTV.MIR.Lowered
open SolarTVBackend.MIR.State (Instruction)

def operand : SolarTVBackend.MIR.State.Operand → Option SolarTV.MIR.Lowered.Operand
  | ⟨.constant value, _⟩ => some (.const value.word)
  | ⟨.local id, _⟩ => some (.value id)
  | _ => none

def instruction (inst : Instruction) : Option Inst := do
  let args ← inst.operands.mapM operand
  match inst.result, inst.operation, args with
  | some dst, .context (.environment 52), [] => some (.effect (some dst) .callvalue [])
  | some dst, .memory .calldataLoad, [off] => some (.effect (some dst) .calldataload [off])
  | some dst, .memory .calldataSize, [] => some (.effect (some dst) .calldatasize [])
  | none, .memory .store, [off, value] => some (.effect none .mstore [off, value])
  | some dst, .notEqual, [a, b] => some (.ne dst a b)
  | some dst, .word, [arg] => some (.word dst arg)
  | some dst, .binary .or _, [a, b] => some (.pure dst .or [a, b])
  | some dst, .binary .add 256, [a, b] => some (.pure dst .add [a, b])
  | some dst, .binary .sub 256, [a, b] => some (.pure dst .sub [a, b])
  | some dst, .binary .xor 256, [a, b] => some (.pure dst .xor [a, b])
  | some dst, .comparison .lt 256, [a, b] => some (.pure dst .lt [a, b])
  | some dst, .comparison .gt 256, [a, b] => some (.pure dst .gt [a, b])
  | some dst, .shift .shr 256, [a, b] => some (.pure dst .shr [a, b])
  | _, _, _ => none

def terminator : SolarTVBackend.MIR.State.Terminator → Option SolarTV.MIR.Lowered.Terminator
  | .branch c yes no => return .branch (← operand c) yes no
  | .switch key fallback cases => do
    let arms ← cases.mapM fun (value, target) => do return (← operand value, target)
    return .switch (← operand key) fallback arms
  | .tailCall callee [] => some (.tailCall callee [])
  | .returndata offset size => return .ret (← operand offset) (← operand size)
  | .reverted offset size => return .revert (← operand offset) (← operand size)
  | _ => none

def block : SolarTVBackend.MIR.State.Block → Option SolarTV.MIR.Lowered.Block
  | ⟨[], instructions, term⟩ => return ⟨[], ← instructions.mapM instruction, ← terminator term⟩
  | _ => none

def function : SolarTVBackend.MIR.State.Function → Option SolarTV.MIR.Lowered.Function
  | ⟨[], [], blocks, _⟩ => return ⟨← blocks.mapM block, [], none⟩
  | _ => none

def translate (functions : SolarTVBackend.MIR.State.Functions) (entry : Nat) :
    Option Module := do
  if functions.map Prod.fst != List.range functions.length || entry ≥ functions.length then
    none
  else
    let bodies ← functions.mapM fun (_, body) => function body
    return ⟨bodies, entry⟩

end Mir

def callOf (message : Message .dencun) (storage : List (Nat × Nat)) : SolarTV.Call :=
  ⟨message.data, message.value.toNat, storage⟩

def environment (message : Message .dencun) : SolarTVBackend.World.Environment :=
  { address := message.currentTarget.toU256.setWidth 160
    codeAddress := (message.codeAddress.getD message.currentTarget).toU256.setWidth 160
    caller := message.caller.toU256.setWidth 160
    origin := message.txEnv.origin.toU256.setWidth 160
    value := message.value
    gasPrice := message.txEnv.gasPrice
    input := bytes message.data
    isStatic := message.isStatic
    depth := message.depth }

open SolarTVBackend.EVM.State in
def completion : SolarTV.Machine.Halt → Stop × List Byte
  | .stop => (.success, [])
  | .ret data => (.success, data)
  | .revert data => (.reverted, data)
  | .invalid => (.exception, [])

theorem mir_load (data : ByteArray) (value : Nat) (storage : List (Nat × Nat)) (offset : Word) :
    SolarTV.Machine.calldataWord ⟨data, value, storage⟩ offset =
      SolarTVBackend.Execution.readWord (bytes data) offset.toNat := by
  rw [SolidCore.Refinement.Solar.Assemble.calldataWord_eq, loadWord_eq]

theorem readStored (memory : SolarTV.Machine.Mem) (word : Word) :
    ((memory.store 0 word).expand 0 32).read 0 32 =
      SolarTVBackend.Execution.wordBytes word := by
  rw [SolarTV.Machine.Mem.expand_store]
  unfold SolarTV.Machine.Mem.read SolarTVBackend.Execution.wordBytes
  apply List.map_congr_left
  intro index bound
  have inside := List.mem_range.mp bound
  simp [SolarTV.Machine.Mem.store, SolarTV.Machine.Mem.expand,
    SolarTV.Memory.byte, inside]

@[simp] theorem readEmpty (memory : SolarTV.Machine.Mem) (offset : Nat) :
    memory.read offset 0 = [] := rfl

end BackendAdapter
