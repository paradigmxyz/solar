import SolarTV.EVMIR.Transforms.CallBudgetProfile

/-! A concrete adversarial child that returns the GAS observation. Its proof
quantifies over the child budget and checks the actual decoded program. -/

namespace SolarTV.EVM.GasObserver
open EvmRules SolarTV.Execution State

def code : List Byte := [0x5a, 0x5f, 0x52, 0x59, 0x5f, 0xf3]

def frame (env : World.Environment) (pc : Nat) (stack : List Word) (memory : List Byte) : Frame :=
  ⟨env, code, pc, stack, memory, [], 0⟩

structure Schema (cfg : Config) : Prop where
  gas : available cfg 0x5a = ⟨true,2,0,0,1⟩
  zero : available cfg 0x5f = ⟨true,2,0,0,1⟩
  store : available cfg 0x52 = ⟨true,3,0,2,0⟩
  size : available cfg 0x59 = ⟨true,2,0,0,1⟩
  ret : available cfg 0xf3 = ⟨true,0,0,2,0⟩

private theorem suffix (schema : Schema cfg) (world : Journal) (env : World.Environment) (word : Word) :
    MeteredPrefix cfg world (frame env 1 [word] []) world
      (frame env 5 [0,32] (wordBytes word)) 4 12 := by
  have push (gas : Nat) : instruction cfg world {frame env 1 [word] [] with gas} =
      if gas < 2 then stepExhausted world else .ok (.next world {frame env 2 [0,word] [] with gas := gas-2}) := by
    simp [frame, instruction, instructionWithImage, code, schema.zero, pureOp, next]
  have store (gas : Nat) : instruction cfg world {frame env 2 [0,word] [] with gas} =
      if gas < 6 then stepExhausted world else
        .ok (.next world {frame env 3 [] (wordBytes word) with gas := gas-6}) := by
    have exactWrite : writeBytes (List.replicate 32 0) 0 (wordBytes word) = wordBytes word := by
      have within : (wordBytes word).length ≤ 32 := by simp
      simp [writeBytes, List.take_of_length_le within, List.drop_eq_nil_iff.mpr]
    simp [frame, instruction, instructionWithImage, code, schema.store, pureOp, next, withMemory,
      memoryCharge, memoryCost, expand, requiredWords, memoryWords, Bind.bind, Except.bind,
      Execution.memoryLimit]
    split
    · rfl
    · exact congrArg (fun memory => Except.ok (Step.next world {frame env 3 [] memory with gas := gas-6}))
        exactWrite
  have size (gas : Nat) : instruction cfg world {frame env 3 [] (wordBytes word) with gas} =
      if gas < 2 then stepExhausted world else
        .ok (.next world {frame env 4 [32] (wordBytes word) with gas := gas-2}) := by
    simp [frame, instruction, instructionWithImage, code, schema.size, pureOp, next]
  have offset (gas : Nat) : instruction cfg world {frame env 4 [32] (wordBytes word) with gas} =
      if gas < 2 then stepExhausted world else
        .ok (.next world {frame env 5 [0,32] (wordBytes word) with gas := gas-2}) := by
    simp [frame, instruction, instructionWithImage, code, schema.zero, pureOp, next]
  exact .step push (.step store (.step size (.step offset (.done _ _))))

private theorem sample (schema : Schema cfg) (world : Journal) (env : World.Environment)
    (gas : Nat) :
    instruction cfg world {frame env 0 [] [] with gas} =
      if gas < 2 then stepExhausted world else
        .ok (.next world {frame env 1 [BitVec.ofNat 256 (gas-2)] [] with gas := gas-2}) := by
  simp [frame, instruction, instructionWithImage, code, schema.gas, pureOp, next]

theorem capture (schema : Schema cfg) (world : Journal) (env : World.Environment)
    (fuel gas : Nat) (paid : 14 ≤ gas) :
    run (fuel+6) cfg world {frame env 0 [] [] with gas} =
      .ok ⟨.success, wordBytes (BitVec.ofNat 256 (gas-2)), world, gas-14, 6⟩ := by
  let word := BitVec.ofNat 256 (gas-2)
  have sampled := sample schema world env gas
  simp only [Nat.not_lt_of_ge (by omega : 2 ≤ gas), ite_false] at sampled
  have ret (balance : Nat) :
      instruction cfg world {frame env 5 [0,32] (wordBytes word) with gas := balance} =
      .ok (.done ⟨.success, wordBytes word, world, balance, 0⟩) := by
    have data : readBytes (wordBytes word) 0 32 = wordBytes word := by
      simpa only [wordBytes_length] using readBytes_entire (wordBytes word)
    simp [frame, instruction, instructionWithImage, code, schema.ret, pureOp, withMemory,
      memoryCharge, memoryCost, expand, requiredWords, memoryWords, Bind.bind, Except.bind,
      Execution.memoryLimit, data]
  rw [show fuel+6 = (fuel+5)+1 by omega, run_next _ sampled]
  have tail := (suffix schema world env word).paid_halt
    (fun balance => ⟨.success,wordBytes word,world,balance,0⟩) ret fuel (gas-2) (by omega)
  simpa only [Nat.add_assoc] using (show _ = _ from by
    rw [show fuel+5 = fuel+1+4 by omega, tail]
    simp [Bind.bind, Except.bind, Pure.pure, Except.pure, word,
      show gas-2-12 = gas-14 by omega])

theorem exhausted (schema : Schema cfg) (world : Journal) (env : World.Environment)
    (fuel gas : Nat) (short : gas < 14) :
    ∃ result, run (fuel+6) cfg world {frame env 0 [] [] with gas} = .ok result ∧
      result.stop = .outOfGas := by
  have sampled := sample schema world env gas
  rw [show fuel+6 = (fuel+5)+1 by omega]
  by_cases first : gas < 2
  · simp only [first, ite_true, stepExhausted] at sampled
    rw [run_done _ sampled]
    exact ⟨_, rfl, rfl⟩
  · rw [run_next _ (by simpa only [first, ite_false] using sampled)]
    obtain ⟨result, runs, stop, _, _, _⟩ :=
      (suffix schema world env (BitVec.ofNat 256 (gas-2))).unpaid (fuel+1) (gas-2) (by omega)
    rw [show fuel+5 = fuel+1+4 by omega, runs]
    exact ⟨_, rfl, stop⟩

structure Site (cfg : Config) (parent : World.Environment) (destination : Address) : Prop where
  schema : Schema cfg
  known : cfg.unknownCode ≠ some destination
  ordinary : precompile cfg.fork destination = false
  depth : parent.depth < 1024

def request (destination : Address) (input : List Byte) : Calls.Message :=
  ⟨.staticcall, destination, 0, input⟩

def childCode (destination : Address) : ExecutionCode := ⟨destination, code, false⟩

private def childEnv (parent : World.Environment) (destination : Address) (input : List Byte) :
    World.Environment :=
  {Calls.childEnvironment parent (request destination input) with codeAddress := destination}

theorem paid_reply (site : Site cfg parent destination) (checkpoint : Journal)
    (input : List Byte) (fuel gas : Nat) (paid : 14 ≤ gas) :
    executeCall (run (fuel+6) cfg) cfg checkpoint parent (request destination input)
      (childCode destination) gas =
        .ok ⟨1, wordBytes (BitVec.ofNat 256 (gas-2)), checkpoint, gas-14, 6⟩ := by
  have ran := capture site.schema checkpoint (childEnv parent destination input) fuel gas paid
  simp [executeCall, request, childCode, site.known, site.ordinary,
    Nat.not_le_of_gt site.depth, Bind.bind, Except.bind, Pure.pure, Except.pure]
  exact ran ▸ rfl

theorem unpaid_reply (site : Site cfg parent destination) (checkpoint : Journal)
    (input : List Byte) (fuel gas : Nat) (short : gas < 14) :
    ∃ work, executeCall (run (fuel+6) cfg) cfg checkpoint parent (request destination input)
      (childCode destination) gas = .ok ⟨0, [], checkpoint, 0, work⟩ := by
  obtain ⟨result, ran, stop⟩ := exhausted site.schema checkpoint
    (childEnv parent destination input) fuel gas short
  refine ⟨result.work, ?_⟩
  simp [executeCall, request, childCode, site.known, site.ordinary,
    Nat.not_le_of_gt site.depth, Bind.bind, Except.bind, Pure.pure, Except.pure]
  erw [ran]
  simp [stop]

/-- A total checked budget-sensitive policy for an actual STATICCALL child.
The proof rules out interpreter errors even on every underfunded path. -/
def policy (site : Site cfg parent destination) (checkpoint : Journal)
    (input : List Byte) (fuel : Nat) :
    CallPolicy.Budgeted (run (fuel+6) cfg) cfg checkpoint parent
      (request destination input) (childCode destination) :=
  CallPolicy.Budgeted.ofRuns fun gas => by
    by_cases short : gas < 14
    · obtain ⟨_, ran⟩ := unpaid_reply site checkpoint input fuel gas short
      exact ⟨_, ran⟩
    · exact ⟨_, paid_reply site checkpoint input fuel gas (by omega)⟩

theorem underfunded_related (site : Site cfg parent destination) (checkpoint : Journal)
    (input : List Byte) (fuel oldGas newGas : Nat) (oldShort : oldGas < 14) (newShort : newGas < 14) :
    CallPolicy.RelatedReplies ((policy site checkpoint input fuel).reply oldGas)
      ((policy site checkpoint input fuel).reply newGas) := by
  obtain ⟨_, old⟩ := unpaid_reply site checkpoint input fuel oldGas oldShort
  obtain ⟨_, new⟩ := unpaid_reply site checkpoint input fuel newGas newShort
  simp only [policy, CallPolicy.Budgeted.ofRuns, old, new, Except.toOption, Option.getD_some]
  exact ⟨rfl, rfl, rfl⟩

theorem different_replies (site : Site cfg parent destination) (checkpoint : Journal)
    (input : List Byte) (fuel oldGas newGas : Nat) (oldPaid : 14 ≤ oldGas) (newPaid : 14 ≤ newGas)
    (different : BitVec.ofNat 256 (oldGas-2) ≠ BitVec.ofNat 256 (newGas-2)) :
    ¬ CallPolicy.RelatedReplies ((policy site checkpoint input fuel).reply oldGas)
      ((policy site checkpoint input fuel).reply newGas) := by
  intro related
  apply different
  have data := related.data
  simp [policy, CallPolicy.Budgeted.ofRuns, paid_reply site checkpoint input fuel oldGas oldPaid,
    paid_reply site checkpoint input fuel newGas newPaid, Except.toOption] at data
  simpa only [flatten_wordBytes] using congrArg (fun bytes => (BitVec.flattenList bytes).setWidth 256) data

end SolarTV.EVM.GasObserver
