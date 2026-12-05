import EntryCertificate

/-!
# Entry: the acceptance receipt's statement, with solar-verify's exported specification

One proposition, fixed apart from its proof, that the closure replay checks against:

1. `Certified.entry_f4f02513.Final.Statement`, the certification driver's published statement for
   the NatSpec-annotated `Entry.sol` (f4f02513…, the same runtime bytes as the verbatim source)
   compiled with `-Ogas --evm-version osaka`: the exact fresh runtime bytes, and
   `Generic.Expected` against SolidCore's checked source with solar-verify's exported spec (valid
   calls, allowed statuses, postcondition, gas bound, coverage and non-vacuity) under EthLib's
   Osaka (`.fusaka`) message semantics;
2. the backend's runtime is those exact bytes;
3. `stage_match`: the driver's first lowered MIR and the backend's give the same result on every
   call;
4. `spec_to_bytecode`: on every call the statement covers, the source's result, which the exported
   spec allows and meets, is what EthLib's Osaka frame does on the exact bytes, through the backend
   proof, at every gas.
-/

namespace EntryCertificate

/-- The receipt's statement. -/
def Receipt : Prop :=
  Certified.entry_f4f02513.Final.Statement ∧
    BackendAdapter.runtime.data.toList.map (·.toNat) = Certified.entry_f4f02513.Final.runtimeBytes ∧
    (type_of% @BackendAdapter.stage_match) ∧
    (type_of% @spec_to_bytecode)

theorem receipt : Receipt :=
  ⟨Certified.entry_f4f02513.Final.final, runtime_bytes, @BackendAdapter.stage_match, @spec_to_bytecode⟩

#print axioms receipt

end EntryCertificate
