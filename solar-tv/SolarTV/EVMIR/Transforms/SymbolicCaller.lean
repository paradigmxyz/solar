import SolarTV.EVMIR.Transforms.FundedCallWindow
import SolarTV.EVMIR.State.MeteredPrefix
import SolarTV.EVMIR.State.GasTrace
import SolarTV.MIR.Transforms.CallDebit

/-! Derive the gas inputs of an emitted zero-value, empty-input CALL from
its checked caller prefix and the actual GAS instruction. Output ranges,
caller gas, and the world can be symbolic. The child and suffix run in the
ordinary interpreter, including child reentry and rollback. -/

namespace SolarTV.EVM.SymbolicCaller
open EvmRules SolarTV.Execution State

def site (target offset size : Word) (tail : Stack) : FundedCallWindow.Operands :=
  ⟨target,0,0,offset,size,tail⟩

def charge (cfg : Config) (world : Journal) (frame : Frame) (target offset size : Word) : Nat :=
  let (_,resolution,_) := executionCode cfg.fork world (target.setWidth 160)
  callBoundaryCharge cfg world ⟨.call,target.setWidth 160,0,[]⟩ 0xf1 resolution 0 0 +
    memoryCharge frame.memory offset.toNat size.toNat

def issue (cfg : Config) (world : Journal) (frame : Frame)
    (target offset size : Word) (tail : Stack) : Action := do
  let (code,_,entered) := executionCode cfg.fork world (target.setWidth 160)
  let fee := charge cfg world frame target offset size
  if cfg.unknownCode == some code.address then throw "MIR root runtime code is unknown"
  else if frame.gas-2 < fee then stepExhausted world
  else
    let memory ← expand frame.memory offset.toNat size.toNat
    return .call ⟨.call,target.setWidth 160,0,[]⟩ offset.toNat size.toNat
      (BitVec.ofNat 256 (frame.gas-2)).toNat code entered
      {frame with pc := frame.pc+2, stack := tail, memory, gas := frame.gas-2-fee}

theorem issue_unpaid (cfg : Config) (world : Journal) (frame : Frame)
    (target offset size : Word) (tail : Stack) (known : cfg.unknownCode = none)
    (short : frame.gas-2 < charge cfg world frame target offset size) :
    issue cfg world frame target offset size tail = stepExhausted world := by
  rcases resolved : executionCode cfg.fork world (target.setWidth 160) with ⟨code,resolution,entered⟩
  simp [issue, resolved, known, short]

/-- Price the output interval before attempting to allocate it. A small
balance halts even when the requested interval exceeds the model limit. -/
theorem decode (cfg : Config) (world : Journal) (frame : Frame)
    (target offset size : Word) (tail : Stack)
    (fork : cfg.fork = .cancun)
    (opcode : frame.code[frame.pc+1]? = some 0xf1)
    (schema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (stack : frame.stack = (site target offset size tail).stack .call)
    (space : frame.stack.length < 1024)
    (input : expand frame.memory 0 0 = .ok frame.memory) :
    instruction cfg world (MessageBoundary.afterGas frame) =
      issue cfg world frame target offset size tail := by
  have room : (MessageBoundary.afterGas frame).stack.length ≤ 1024 := by
    simp only [MessageBoundary.afterGas, List.length_cons]
    omega
  rw [FundedCallWindow.message_action cfg world (MessageBoundary.afterGas frame)
    (site target offset size tail) .call 2600 (BitVec.ofNat 256 (frame.gas-2))
    fork opcode schema (by simp only [MessageBoundary.afterGas, stack]) room]
  rcases resolved : executionCode cfg.fork world (target.setWidth 160) with ⟨code,resolution,entered⟩
  let access := callBoundaryCharge cfg world ⟨.call,target.setWidth 160,0,[]⟩ 0xf1 resolution 0 0
  let growth := memoryCharge frame.memory offset.toNat size.toNat
  have emptyCharge : memoryCharge frame.memory 0 0 = 0 := by
    simp [memoryCharge, requiredWords]
  simp only [FundedCallWindow.Operands.destination, site, FundedCallWindow.Kind.opcode,
    FundedCallWindow.Kind.message, issue, charge, resolved, withMemory, MessageBoundary.afterGas]
  by_cases unknown : (cfg.unknownCode == some code.address) = true
  · simp [unknown, throw, throwThe, MonadExceptOf.throw]
  · simp only [unknown, Bool.false_eq_true, ite_false, show (0 : Word).toNat = 0 from rfl,
      show (0xf1 : Byte).toNat = 0xf1 from rfl, emptyCharge, Nat.add_zero, Nat.zero_add]
    change (if frame.gas-2 < access then _ else _) =
      (if frame.gas-2 < access+growth then _ else _)
    by_cases short : frame.gas-2 < access
    · simp [short, show frame.gas-2 < access+growth by omega]
    · simp only [short, ite_false, input, Bind.bind, Except.bind]
      change (if frame.gas-2-access < growth then _ else _) =
        (if frame.gas-2 < access+growth then _ else _)
      by_cases total : frame.gas-2 < access+growth
      · simp only [total, show frame.gas-2-access < growth by omega, ite_true]
      · simp only [total, show ¬ frame.gas-2-access < growth by omega, ite_false]
        simp only [FundedCallWindow.Operands.message,
          FundedCallWindow.Operands.destination, FundedCallWindow.Kind.message,
          show (0 : Word).toNat = 0 from rfl, readBytes, List.range_zero, List.map_nil,
          Nat.sub_sub, Nat.add_assoc, Pure.pure, Except.pure]

/-- A payable output interval gives the actual EIP-150 budget. The cap is
computed from the gas after GAS, account access and memory expansion. -/
theorem forwards (cfg : Config) (world : Journal) (frame : Frame)
    (target offset size : Word) (tail : Stack) (memory : List Byte)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (paid : charge cfg world frame target offset size ≤ frame.gas-2)
    (expanded : expand frame.memory offset.toNat size.toNat = .ok memory)
    (word : frame.gas < 2^256) (depth : frame.environment.depth < 1024) :
    let available := frame.gas-2-charge cfg world frame target offset size
    let cap := available-available/64
    (issue cfg world frame target offset size tail).map (fun step =>
      GasTrace.callDebit cfg step 0) =
      .ok (some ⟨available,frame.gas-2,cap,cap,0⟩) := by
  rcases resolved : executionCode cfg.fork world (target.setWidth 160) with ⟨code,resolution,entered⟩
  have fits : frame.gas-2 < 2^256 := by omega
  have enough : frame.gas-2-charge cfg world frame target offset size -
      (frame.gas-2-charge cfg world frame target offset size)/64 ≤ frame.gas-2 := by omega
  simp only [issue, resolved, known, ite_false,
    Nat.not_lt.mpr paid, expanded, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
  simp [GasTrace.callDebit, Nat.not_le_of_gt depth, Calls.forwardGas, Calls.hasValue,
    fork, Fork.atLeast, Fork.ordinal, BitVec.toNat_ofNat, Nat.mod_eq_of_lt fits,
    Nat.min_eq_right enough, BitVec.ult]

/-- The physical sample and pre-CALL balance also price the direct MIR
operation when the caller's journal and active memory match at the cut. -/
theorem mir_budgets (cfg : Config) (world : Journal) (frame : Frame)
    (target offset size : Word) (grown : List Byte)
    (mirCfg : MIR.State.Config) (mir : MIR.State.Frame) (budgets : List Nat)
    (fork : cfg.fork = .cancun) (mirFork : mirCfg.fork = cfg.fork)
    (gasBefore : mirCfg.layout.gasBefore = some frame.gas)
    (ledger : mirCfg.messageGas = some budgets)
    (selected : budgets[mir.messageGas.length]? = some (frame.gas-2))
    (sameWorld : mir.world = world) (sameMemory : mir.memory = frame.memory)
    (input : expand frame.memory 0 0 = .ok frame.memory)
    (output : expand frame.memory offset.toNat size.toNat = .ok grown)
    (samplePaid : 2 ≤ frame.gas) (word : frame.gas < 2^256) :
    let (_,resolution,_) := executionCode cfg.fork world (target.setWidth 160)
    let message : Calls.Message := ⟨.call,target.setWidth 160,0,[]⟩
    let sampled := BitVec.ofNat 256 (frame.gas-2)
    let fee := charge cfg world frame target offset size
    let available := frame.gas-2-fee
    let cap := available-available/64
    MIR.State.layoutOperation mirCfg mir .gasSample [] = .ok (.returned (some sampled,mir)) ∧
      MIR.State.callBudget mirCfg mir cfg grown message 0xf1 resolution (some sampled) =
        .ok (if frame.gas-2 < fee then none else some (cap,available-cap)) := by
  rcases resolved : executionCode cfg.fork world (target.setWidth 160) with ⟨code,resolution,entered⟩
  simp only [resolved, charge]
  constructor
  · simp [MIR.State.layoutOperation, gasBefore, MIR.State.required, Nat.not_lt.mpr samplePaid,
      Bind.bind, Except.bind]
  · let message : Calls.Message := ⟨.call,target.setWidth 160,0,[]⟩
    have price := MIR.CallDebit.charge_eq cfg world message 0xf1 resolution
      frame.memory frame.memory grown 0 0 offset.toNat size.toNat input output
    have inputFree : memoryCharge frame.memory 0 0 = 0 := by simp [memoryCharge, requiredWords]
    simp only [message, inputFree, Nat.add_zero] at price
    have fits : frame.gas-2 < 2^256 := by omega
    simp only [MIR.State.callBudget, ledger, selected, MIR.State.required, sameWorld, sameMemory,
      Bind.bind, Except.bind, Option.map_some, Option.getD_some, fork, mirFork]
    rw [price]
    split
    · rfl
    · have cap (tariff : Nat) : min (frame.gas-2)
          (frame.gas-2-tariff-(frame.gas-2-tariff)/64) =
          frame.gas-2-tariff-(frame.gas-2-tariff)/64 :=
        Nat.min_eq_right (by omega)
      simp [Calls.forwardGas, Calls.hasValue, Fork.atLeast, Fork.ordinal, BitVec.toNat_ofNat,
        Nat.mod_eq_of_lt fits, cap, Pure.pure, Except.pure]

/-- The caller's starting balance determines both the sampled word and the
pre-CALL balance by the checked prefix debit. Run the ordinary child and
the ordinary continuation with their original work bounds. -/
theorem run_from_entry {cfg : Config} {rootWorld atGas : Journal} {root cut : Frame}
    {count debit : Nat} (path : MeteredPrefix cfg rootWorld root atGas cut count debit)
    (fuel gas : Nat) (target offset size : Word) (tail : Stack)
    (fork : cfg.fork = .cancun)
    (gasOp : cut.code[cut.pc]? = some 0x5a)
    (callOp : cut.code[cut.pc+1]? = some 0xf1)
    (gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩)
    (stack : cut.stack = (site target offset size tail).stack .call)
    (space : cut.stack.length < 1024)
    (input : expand cut.memory 0 0 = .ok cut.memory) :
    if gas < debit then
      ∃ result, run (fuel+2+count) cfg rootWorld {root with gas} = .ok result ∧
        result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else run (fuel+2+count) cfg rootWorld {root with gas} = (do
      let gasBefore := gas-debit
      let cut := {cut with gas := gasBefore}
      if gasBefore < 2 then return ⟨.outOfGas,[],atGas,0,1+count⟩
      let signal ← issue cfg atGas cut target offset size tail
      match ← advance cfg (run fuel cfg) signal with
      | .inl result => return {result with work := result.work+2+count}
      | .inr (spent,world,frame) =>
        let result ← run (fuel-spent) cfg world frame
        return {result with work := result.work+spent+2+count}) := by
  by_cases short : gas < debit
  · obtain ⟨result,ran,stop,data,remaining,_⟩ := path.unpaid (fuel+2) gas short
    simpa only [short, ite_true] using Exists.intro result ⟨ran,stop,data,remaining⟩
  simp only [short, ite_false]
  rw [path.paid (fuel+2) gas (by omega)]
  have sampled := MessageBoundary.sample cfg atGas {cut with gas := gas-debit} gasOp gasSchema space
  by_cases unpaid : gas-debit < 2
  · simp only [unpaid, ite_true, stepExhausted] at sampled
    rw [show fuel+2 = (fuel+1)+1 by omega, run_done (fuel+1) sampled]
    simp [unpaid, Bind.bind, Except.bind, Pure.pure, Except.pure]
  · simp only [unpaid, ite_false] at sampled
    rw [show fuel+2 = (fuel+1)+1 by omega, run_next (fuel+1) sampled]
    rw [run, decode cfg atGas {cut with gas := gas-debit} target offset size tail
      fork callOp callSchema stack space input]
    simp only [unpaid, ite_false, Bind.bind, Except.bind, Pure.pure, Except.pure]
    generalize issue cfg atGas {cut with gas := gas-debit} target offset size tail = action
    cases action with
    | error => rfl
    | ok signal =>
      cases advanced : advance cfg (run fuel cfg) signal with
      | error => simp [advanced]
      | ok outcome =>
        cases outcome with
        | inl result => simp [advanced, Nat.add_assoc]
        | inr continuation =>
          obtain ⟨spent, world, frame⟩ := continuation
          cases resumed : run (fuel-spent) cfg world frame <;>
            simp [advanced, resumed, Nat.add_assoc]

end SolarTV.EVM.SymbolicCaller
