import SolarTV.EVMIR.Transforms.MessageBoundary
import SolarTV.EVMIR.State.MeteredPrefix
import SolarTV.MIR.Transforms.CallDebit
import SolarTV.EVMIR.State.SymbolicEntry

/-! GAS can be read before the caller assembles the CALL stack and memory.
Check those instructions with the sampled word in scope, and use the
later execution balance for preparation and forwarding. -/

namespace SolarTV.EVM.SampledPayload
open EvmRules SolarTV.Execution State

def sampled (frame : Frame) (word : Word) : Frame :=
  {frame with pc := frame.pc+1, stack := word :: frame.stack}

/-- The checked debit includes the instructions on both sides of GAS. The
word passed to the second path comes from the balance before that path. -/
theorem fromEntry {cfg : Config} {journal atGas atCall : Journal} {root before : Frame}
    {prefixWork prefixCost betweenWork betweenCost : Nat}
    (head : MeteredPrefix cfg journal root atGas before prefixWork prefixCost)
    (boundary : Word → Frame)
    (between : ∀ word, MeteredPrefix cfg atGas (sampled before word) atCall
      (boundary word) betweenWork betweenCost)
    (gasOp : before.code[before.pc]? = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (space : before.stack.length < 1024)
    (fuel gas : Nat) :
    let debit := prefixCost+2+betweenCost
    let work := prefixWork+1+betweenWork
    if gas < debit then
      ∃ result, run (fuel+work) cfg journal {root with gas} = .ok result ∧
        result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else
      run (fuel+work) cfg journal {root with gas} = (do
        let word := BitVec.ofNat 256 (gas-prefixCost-2)
        let result ← run fuel cfg atCall {boundary word with gas := gas-debit}
        return {result with work := result.work+work}) := by
  dsimp only
  rw [show fuel+(prefixWork+1+betweenWork) = (fuel+betweenWork+1)+prefixWork by omega]
  by_cases shortPrefix : gas < prefixCost
  · obtain ⟨result,ran,stop,data,left,_⟩ := head.unpaid (fuel+betweenWork+1) gas shortPrefix
    simp only [show gas < prefixCost+2+betweenCost by omega, ite_true]
    exact ⟨result,ran,stop,data,left⟩
  rw [head.paid (fuel+betweenWork+1) gas (by omega)]
  have step := MessageBoundary.sample cfg atGas {before with gas := gas-prefixCost} gasOp schema space
  by_cases shortGas : gas-prefixCost < 2
  · simp only [show gas < prefixCost+2+betweenCost by omega, ite_true]
    rw [run_done _ (by simpa only [shortGas, ite_true, stepExhausted] using step)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  rw [run_next _ (by simpa only [shortGas, ite_false] using step)]
  let word := BitVec.ofNat 256 (gas-prefixCost-2)
  rw [show MessageBoundary.afterGas {before with gas := gas-prefixCost} =
    {sampled before word with gas := gas-prefixCost-2} from rfl]
  by_cases short : gas < prefixCost+2+betweenCost
  · obtain ⟨result,ran,stop,data,left,_⟩ :=
      (between word).unpaid fuel (gas-prefixCost-2) (by omega)
    simp only [short, ite_true, ran]
    exact ⟨_,rfl,stop,data,left⟩
  · simp only [short, ite_false]
    rw [(between word).paid fuel (gas-prefixCost-2) (by omega)]
    have balance : gas-prefixCost-2-betweenCost = gas-(prefixCost+2+betweenCost) := by omega
    rw [balance]
    cases run fuel cfg atCall {boundary word with gas := gas-(prefixCost+2+betweenCost)} <;>
      simp [Bind.bind, Except.bind, Pure.pure, Except.pure, Nat.add_assoc, Nat.add_comm,
        Nat.add_left_comm]

structure Site where
  target : Word
  value : Word
  inputOffset : Word
  inputSize : Word
  outputOffset : Word
  outputSize : Word
  tail : Stack

def Site.stack (site : Site) (request : Word) : Stack :=
  request :: site.target :: site.value :: site.inputOffset :: site.inputSize ::
    site.outputOffset :: site.outputSize :: site.tail

def Site.message (site : Site) (memory : List Byte) : Calls.Message :=
  ⟨.call,site.target.setWidth 160,site.value,
    readBytes memory site.inputOffset.toNat site.inputSize.toNat⟩

def Site.action (site : Site) (cfg : Config) (journal : Journal) (parent : Frame)
    (request : Word) : Action :=
  let destination := site.target.setWidth 160
  let (code,resolution,entered) := executionCode cfg.fork journal destination
  if cfg.unknownCode == some code.address then .error "MIR root runtime code is unknown" else
    withMemory journal parent (callBoundaryCharge cfg journal ⟨.call,destination,site.value,[]⟩
      0xf1 resolution 0 0) site.inputOffset.toNat site.inputSize.toNat fun input =>
    withMemory journal input 0 site.outputOffset.toNat site.outputSize.toNat fun active =>
      .ok (.call (site.message active.memory) site.outputOffset.toNat site.outputSize.toNat
        request.toNat code entered {active with stack := site.tail, pc := parent.pc+1})

theorem Site.decoded (site : Site) (cfg : Config) (journal : Journal) (parent : Frame)
    (request : Word) (base : Nat)
    (fork : cfg.fork = .cancun) (mutable : parent.environment.isStatic = false)
    (opcode : parent.code[parent.pc]? = some 0xf1)
    (schema : available cfg 0xf1 = ⟨true,base,0,7,1⟩)
    (stack : parent.stack = site.stack request) (space : parent.stack.length ≤ 1024) :
    instruction cfg journal parent = site.action cfg journal parent request := by
  obtain ⟨inside,_⟩ := List.getElem?_eq_some_iff.mp opcode
  have fit : ¬ 1024 < site.tail.length+1 := by
    simp [stack, Site.stack] at space
    omega
  have inputs : ¬ site.tail.length+1+1+1+1+1+1+1 < 7 := by omega
  simp [instruction, instructionWithImage, opcode, schema, Nat.not_le_of_gt inside,
    stack, Site.stack, Site.action, Site.message, fork, Fork.atLeast, Fork.ordinal, mutable,
    pureOp, fit, inputs, withMemory, Bind.bind, Except.bind]

def Site.fee (site : Site) (cfg : Config) (journal : Journal)
    (parent : Frame) (active : List Byte) : Nat :=
  let (_,resolution,_) := executionCode cfg.fork journal (site.target.setWidth 160)
  callBoundaryCharge cfg journal (site.message active) 0xf1 resolution
    (memoryWords parent.memory) (memoryWords active)

/-- The same resource split prices the reached MIR and physical message.
A request sampled before further debits still reaches the EIP-150 cap.
A nonzero transfer adds a stipend to the child and leaves the cap charged
to the parent. -/
theorem Site.boundary (site : Site) (cfg : Config) (journal : Journal)
    (parent : Frame) (request : Word) (input active : List Byte)
    (mirCfg : MIR.State.Config) (mir : MIR.State.Frame) (budgets : List Nat)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (sameFork : mirCfg.fork = cfg.fork)
    (sameWorld : mir.world = journal) (sameMemory : mir.memory = parent.memory)
    (ledger : mirCfg.messageGas = some budgets)
    (selected : budgets[mir.messageGas.length]? = some parent.gas)
    (enoughRequest : parent.gas ≤ request.toNat)
    (inputOk : expand parent.memory site.inputOffset.toNat site.inputSize.toNat = .ok input)
    (outputOk : expand input site.outputOffset.toNat site.outputSize.toNat = .ok active) :
    let (code,resolution,entered) := executionCode cfg.fork journal (site.target.setWidth 160)
    let fee := site.fee cfg journal parent active
    let balance := parent.gas-fee
    let cap := balance-balance/64
    let stipend := if site.value = 0 then 0 else 2300
    site.action cfg journal parent request =
      (if parent.gas < fee then stepExhausted journal else
        .ok (.call (site.message active) site.outputOffset.toNat site.outputSize.toNat
          request.toNat code entered {parent with
            stack := site.tail
            pc := parent.pc+1
            memory := active
            gas := balance})) ∧
    MIR.State.callBudget mirCfg mir cfg active (site.message active) 0xf1 resolution (some request) =
      .ok (if parent.gas < fee then none else some (cap+stipend,balance-cap)) ∧
    Calls.forwardGas cfg.fork balance request.toNat (Calls.hasValue (site.message active)) =
      some ⟨cap,cap+stipend⟩ := by
  rcases resolved : executionCode cfg.fork journal (site.target.setWidth 160) with ⟨code,resolution,entered⟩
  simp only [Site.fee, resolved]
  let charge := callBoundaryCharge cfg journal (site.message active) 0xf1 resolution
    (memoryWords parent.memory) (memoryWords active)
  have affordable : min request.toNat (parent.gas-charge-(parent.gas-charge)/64) =
      parent.gas-charge-(parent.gas-charge)/64 := Nat.min_eq_right (by omega)
  have forward : Calls.forwardGas cfg.fork (parent.gas-charge) request.toNat
      (Calls.hasValue (site.message active)) =
      some ⟨parent.gas-charge-(parent.gas-charge)/64,
        parent.gas-charge-(parent.gas-charge)/64+(if site.value = 0 then 0 else 2300)⟩ := by
    have tangerine : Fork.cancun.atLeast .tangerineWhistle = true := rfl
    simp [Calls.forwardGas, fork, tangerine, affordable, Calls.hasValue, Site.message]
  refine ⟨?_,?_,forward⟩
  · simp only [Site.action, resolved, known]
    have base : callBoundaryCharge cfg journal ⟨.call,site.target.setWidth 160,site.value,[]⟩
        0xf1 resolution 0 0 =
        callBoundaryCharge cfg journal (site.message active) 0xf1 resolution 0 0 := rfl
    rw [base, MIR.CallDebit.prepare_eq _ _ _ _ _ _ _ _ _ _ _ _ inputOk outputOk]
    have price : charge = callBoundaryCharge cfg journal (site.message active) 0xf1 resolution
        (memoryWords parent.memory) (memoryWords active) := rfl
    by_cases short : parent.gas < charge
    · simp [EVM.CallBudget.charged, ← price, short, Nat.not_le.mpr short]
    · simp [EVM.CallBudget.charged, ← price, short, Nat.le_of_not_gt short]
  · change MIR.State.callBudget mirCfg mir cfg active (site.message active) 0xf1 resolution
      (some request) = .ok (if parent.gas < charge then none else
        some (parent.gas-charge-(parent.gas-charge)/64+(if site.value = 0 then 0 else 2300),
          parent.gas-charge-(parent.gas-charge-(parent.gas-charge)/64)))
    simp only [MIR.State.callBudget, ledger, selected, MIR.State.required, sameWorld, sameMemory,
      Bind.bind, Except.bind, Option.map_some, Option.getD_some, sameFork]
    change (if parent.gas < charge then _ else _) = _
    split
    · rfl
    · change pure ((Calls.forwardGas cfg.fork (parent.gas-charge) request.toNat
        (Calls.hasValue (site.message active))).map
          (fun b => (b.supplied,parent.gas-charge-b.charged))) = _
      rw [forward]
      rfl

theorem readAppendedWord (head : List Byte) (word : Word) :
    readWord (head ++ wordBytes word) head.length = word := by
  have bytes : readBytes (head ++ wordBytes word) head.length 32 = readBytes (wordBytes word) 0 32 := by
    unfold readBytes
    apply List.map_congr_left
    intro i _
    simp [List.getElem?_append_right (by omega : head.length ≤ head.length+i)]
  calc
    readWord (head ++ wordBytes word) head.length = readWord (wordBytes word) 0 := by
      exact congrArg (fun xs => (BitVec.flattenListFast xs).setWidth 256) bytes
    _ = word := SymbolicEntry.loadWord word

end SolarTV.EVM.SampledPayload
