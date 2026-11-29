import EntryCertificate
import EntryProperty

/-!
# Entry: the acceptance receipt's statement

One proposition, fixed apart from its proof, that the closure replay checks against:

1. `Certified.entry_6f767ae4.Final.Statement`, the certification driver's published statement for
   `Entry.sol` (6f767ae4…) compiled with `-Ogas --evm-version osaka`: the exact fresh runtime bytes,
   and `Shapes.Compiled` against SolidCore's checked source on the valid calls (inhabited valid
   calls, equivalence with the gas bound, termination, and resources from the gas bound on), under
   EthLib's Osaka (`.fusaka`) message semantics;
2. the backend's runtime is those exact bytes;
3. `stage_match`: the driver's first lowered MIR and the backend's give the same result on every
   call;
4. `source_to_bytecode`: the source's result is what EthLib's Osaka frame does on the exact bytes,
   through the backend proof, at every gas;
5. `echo_property`: `echo`'s NatSpec (`succeeds-if msg.value == 0 && enabled`,
   `ensures result == value`) on the exact bytes in EthLib's Osaka frame;
6. `premises_satisfiable`: a concrete `echo(true, 7)` message meets the property's premises.
-/

namespace EntryCertificate
open BackendAdapter
open SolarTVBackend.Execution (readWord)
open BackendRules
open EthLib.Base EthLib.Execution.State EthLib.Execution.Evm

/-- The calldata of `echo(true, 7)`: the selector, then the words 1 and 7. -/
def witnessData : ByteArray :=
  ⟨#[0x8f, 0x51, 0xed, 0xf8] ++ Array.replicate 31 0 ++ #[1] ++ Array.replicate 31 0 ++ #[7]⟩

/-- The driver's own message (`Target.message`) of that call on the exact runtime. -/
def witnessMsg : Message .fusaka :=
  SolidCore.Refinement.Target.message BackendAdapter.runtime ⟨witnessData, 0, []⟩

set_option maxRecDepth 100000 in
/-- The property's premises are satisfiable, and by a call on which it promises success. -/
theorem premises_satisfiable :
    witnessMsg.code = BackendAdapter.runtime ∧
      Evm.shr 224#256 (readWord (environment witnessMsg).input 0) = 2404511224#256 ∧
      68 ≤ witnessMsg.data.size ∧ witnessMsg.data.size < 2 ^ 256 ∧
      (environment witnessMsg).value = 0#256 ∧ readWord (environment witnessMsg).input 4 = 1#256 := by
  refine ⟨rfl, ?_, ?_, ?_, ?_, ?_⟩ <;> decide +kernel

/-- The receipt's statement. -/
def Receipt : Prop :=
  Certified.entry_6f767ae4.Final.Statement ∧
    BackendAdapter.runtime.data.toList.map (·.toNat) = Certified.entry_6f767ae4.Final.runtimeBytes ∧
    (type_of% @BackendAdapter.stage_match) ∧
    (type_of% @source_to_bytecode) ∧
    (type_of% @echo_property) ∧
    (type_of% premises_satisfiable)

theorem receipt : Receipt :=
  ⟨Certified.entry_6f767ae4.Final.final, runtime_bytes, @BackendAdapter.stage_match,
    @source_to_bytecode, @echo_property, premises_satisfiable⟩

#print axioms receipt

end EntryCertificate
