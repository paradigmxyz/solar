import SolarTV.MIR.State.Observe

/-! Executable semantic invariants for the direct MIR interpreter. Phi operands
are simultaneous even on cyclic edges; work limits cannot establish equivalence.
Normal returns expose memory and transient cells, unlike transaction termination.
These checks do not invoke the backend or its physical frame conventions. -/

namespace SolarTV.MIR.State
open EvmRules SolarTV.Execution
set_option maxRecDepth 4096

theorem work_limit_is_not_equivalence (reason : String) (other : Run) :
    ¬ equivalent (.error reason) other := by
  simp [equivalent]

theorem simultaneous_phis :
    ((enter (some 1)
      [⟨0,.word 256,[(1,⟨.local 1,.word 256⟩)]⟩,⟨1,.word 256,[(1,⟨.local 0,.word 256⟩)]⟩]
      ⟨⟨[],[],[],[],[],0⟩,[],[],[(0,.scalar ⟨256,7⟩),(1,.scalar ⟨256,9⟩)],[],0,0,[]⟩).map (·.locals)) =
      .ok [(1,.scalar ⟨256,7⟩),(0,.scalar ⟨256,9⟩)] := by with_unfolding_all rfl

theorem live_memory_is_observable :
    ¬ equivalent
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[],0,0,[]⟩)
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[1],[],0,0,[]⟩) := by decide +kernel

theorem live_transient_is_observable :
    ¬ equivalent
      (.ok ⟨.returned [],⟨[{address:=1}],[],[],[],[],0⟩,[],[],0,0,[]⟩)
      (.ok ⟨.returned [],⟨[{address:=1,transient:=[(0,7)]}],[],[],[],[],0⟩,[],[],0,0,[]⟩) := by decide +kernel

theorem live_return_data_is_observable :
    ¬ equivalent
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[1],0,0,[]⟩)
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[2],0,0,[]⟩) := by decide +kernel

theorem live_boundary_budgets_are_observable :
    ¬ equivalent
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[],0,0,[]⟩)
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[],0,1,[]⟩) := by decide +kernel

theorem terminal_boundary_budgets_are_dead :
    equivalent
      (.ok ⟨.success [],⟨[],[],[],[],[],0⟩,[],[],0,0,[]⟩)
      (.ok ⟨.success [],⟨[],[],[],[],[],0⟩,[],[],0,1,[]⟩) := by decide +kernel

theorem creation_cursor_is_observable :
    ¬ equivalent
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[],0,0,[]⟩)
      (.ok ⟨.returned [],⟨[],[],[],[],[],0⟩,[],[],1,0,[]⟩) := by decide +kernel

private def accountWorld : Journal :=
  {accounts := [{address := 1}], original := [], warmAddresses := [], warmSlots := []}

-- EIP-1052: listed but empty and absent accounts both hash to zero.
example : extCodeHash accountWorld 1 = 0 := by decide +kernel
example : extCodeHash accountWorld 2 = 0 := by decide +kernel
example : extCodeHash {accountWorld with accounts := [{address := 1, nonce := 1}]} 1 =
    Keccak.hash [] := by decide +kernel

private def externalConfig : Config :=
  {fork := .cancun,
   environment :=
    {address := 1, codeAddress := 1, caller := 0, origin := 0, value := 0,
      gasPrice := 0, input := [], isStatic := false, depth := 0},
   context := {chainId := 5},
   available := [], entry := true,
   externalConfig := some
    {fork := .cancun, opcodes := [], root := 1, block := {chainId := 5}, unknownCode := some 1}}

example : (match childConfig externalConfig with
    | .ok config => (config.fork, config.root, config.block, config.unknownCode)
    | .error _ => (.homestead, 0, {}, none)) =
    (.cancun, 1, {chainId := 5}, some 1) := rfl

example : (match childConfig {externalConfig with available := [0]} with
    | .error _ => true
    | .ok _ => false) = true := rfl

example : (match childConfig {externalConfig with
    externalConfig := some
      {fork := .paris, opcodes := [], root := 1, block := {chainId := 5},
       unknownCode := some 1}} with
    | .error _ => true
    | .ok _ => false) = true := rfl

example : (match childConfig {externalConfig with
    externalConfig := some
      {fork := .cancun, opcodes := [], root := 1, block := {chainId := 7},
       unknownCode := some 1}} with
    | .error _ => true
    | .ok _ => false) = true := rfl

example : (match childConfig {externalConfig with
    externalConfig := some
      {fork := .cancun, opcodes := [], root := 9, block := {chainId := 5},
       unknownCode := some 1}} with
    | .error _ => true
    | .ok _ => false) = true := rfl

example : (match childConfig {externalConfig with
    externalConfig := some
      {fork := .cancun, opcodes := [], root := 1, block := {chainId := 5},
       unknownCode := none}} with
    | .error _ => true
    | .ok _ => false) = true := rfl

end SolarTV.MIR.State
