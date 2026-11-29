import SymbolicAbi

/-! A consumer of the generated ABI backend theorem. The two observation
equalities are the adapters supplied by the external semantics. -/

namespace SolarTV.AbiBackendConsumer
open EvmRules Execution EVM.State
set_option autoImplicit false

theorem compose {Observation : Type} (project : Run → Observation)
    (env : World.Environment) (journal : Journal) (fuel gas : Nat)
    {source runtime : Observation}
    (source_agrees : source = project
      (BackendEntry.metered journal (fees env) (runMir env journal) gas))
    (runtime_agrees : runtime = project
      ((EVM.State.execute (fuel + work) cfg journal {(physical env 0 [] []) with gas}).map
        (fun result => {result with work := 0}))) : runtime = source := by
  rw [runtime_agrees, backend, source_agrees]

#print axioms compose

end SolarTV.AbiBackendConsumer
