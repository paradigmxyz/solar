import SolarTV.EVMIR.State.CallPolicy
import SolarTV.EVMIR.State.FundedTrace

/-! Morpho's metered transfer and repayment through a checked token policy.
A child with a small debit consumes the entire available balance when
underfunded. The parent then exhausts at RETURNDATASIZE. -/

namespace SolarTV.EVM.FlashRepayment
open EvmRules SolarTV.Execution State MIR.CallHandoff

structure Site (cfg : Config) (world : Journal) (frame : Frame) where
  request : Request
  tail : Stack
  fork : cfg.fork = .cancun
  known : cfg.unknownCode = none
  gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩
  callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩
  sizeSchema : available cfg 0x3d = ⟨true,2,0,0,1⟩
  push : available cfg 0x60 = ⟨true,3,0,0,1⟩
  zero : available cfg 0x5f = ⟨true,2,0,0,1⟩
  store : available cfg 0x52 = ⟨true,3,0,2,0⟩
  returnOp : available cfg 0xf3 = ⟨true,0,0,2,0⟩
  gasOp : frame.code[frame.pc]? = some 0x5a
  callOp : frame.code[frame.pc+1]? = some 0xf1
  sizeOp : frame.code[frame.pc+2]? = some 0x3d
  shape : frame.stack = request.args ++ tail
  room : tail.length+6 < 1024
  depth : frame.environment.depth < 1024
  input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory
  output : expand frame.memory 0 0 = .ok frame.memory
  code : (destination request world).bytes = CallRefinement.returnTrueCode
  ordinary : precompile cfg.fork (request.destination.setWidth 160) = false

def Site.debit {cfg : Config} {world : Journal} {frame : Frame}
    (site : Site cfg world frame) : Nat :=
  2+charge cfg site.request world+16

def Site.returned {cfg : Config} {world : Journal} {frame : Frame}
    (site : Site cfg world frame) : Frame :=
  {frame with pc := frame.pc+2, stack := 1 :: site.tail, returnData := wordBytes 1}

/-- A token reply proved against the actual child interpreter. The small
debit condition lets an underfunded child consume the whole available
balance before the caller's RETURNDATASIZE. -/
structure Child (cfg : Config) (world : Journal) (frame : Frame) (request : Request) where
  work : Nat
  debit : Nat
  data : List Byte
  journal : Journal
  small : debit < 64
  funded : ∀ fuel gas, debit ≤ gas →
    executeCall (run (fuel+work) cfg) cfg (entered request world) frame.environment
      (request.message frame.memory) (destination request world) gas =
      .ok ⟨1,data,journal,gas-debit,work⟩
  short : ∀ fuel gas, gas < debit → ∃ spent, spent < work ∧
    executeCall (run (fuel+work) cfg) cfg (entered request world) frame.environment
      (request.message frame.memory) (destination request world) gas =
      .ok ⟨0,[],entered request world,0,spent⟩

def Child.start (world : Journal) (frame : Frame) (request : Request) (gas : Nat) : Frame :=
  let code := destination request world
  {environment := {Calls.childEnvironment frame.environment (request.message frame.memory) with
    codeAddress := code.address}, code := code.bytes, gas}

def Child.ofPath {cfg world frame request next after count debit}
    (known : cfg.unknownCode = none) (depth : frame.environment.depth < 1024)
    (ordinary : precompile cfg.fork (request.destination.setWidth 160) = false) (probe : Nat)
    (path : MeteredPrefix cfg (entered request world) (start world frame request probe) next after count debit)
    (small : debit < 64) (data : List Byte)
    (halt : ∀ gas, instruction cfg next {after with gas} = .ok (.done ⟨.success,data,next,gas,0⟩)) :
    Child cfg world frame request where
  work := count+1
  debit := debit
  data := data
  journal := next
  small := small
  funded := fun fuel gas paid => by
    have child := path.paid_halt (fun n => ⟨.success,data,next,n,0⟩) halt fuel gas paid
    rw [show fuel+1+count = fuel+(count+1) by omega] at child
    simp [executeCall, known, Request.message, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
      destination, transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
    erw [child]
    simp [Nat.add_comm]
  short := fun fuel gas short => by
    obtain ⟨result,executed,failed,_,_,work⟩ := path.unpaid (fuel+1) gas short
    refine ⟨result.work,by omega,?_⟩
    rw [show fuel+1+count = fuel+(count+1) by omega] at executed
    simp [executeCall, known, Request.message, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
      destination, transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
    erw [executed]
    simp [failed]

structure PolicySite (cfg : Config) (world : Journal) (frame : Frame) where
  request : Request
  tail : Stack
  fork : cfg.fork = .cancun
  known : cfg.unknownCode = none
  gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩
  callSchema : available cfg 0xf1 = ⟨true,2600,0,7,1⟩
  sizeSchema : available cfg 0x3d = ⟨true,2,0,0,1⟩
  gasOp : frame.code[frame.pc]? = some 0x5a
  callOp : frame.code[frame.pc+1]? = some 0xf1
  sizeOp : frame.code[frame.pc+2]? = some 0x3d
  shape : frame.stack = request.args ++ tail
  room : tail.length+6 < 1024
  depth : frame.environment.depth < 1024
  input : expand frame.memory request.offset.toNat request.length.toNat = .ok frame.memory
  output : expand frame.memory 0 0 = .ok frame.memory
  child : Child cfg world frame request

def PolicySite.debit {cfg world frame} (site : PolicySite cfg world frame) : Nat :=
  2+charge cfg site.request world+site.child.debit

def PolicySite.returned {cfg world frame} (site : PolicySite cfg world frame) : Frame :=
  {frame with pc := frame.pc+2, stack := 1 :: site.tail, returnData := site.child.data}

theorem PolicySite.paid (site : PolicySite cfg world frame) :
    FundedTrace cfg world frame site.child.journal site.returned
      (site.child.work+2) site.debit site.debit :=
  funded_zero_call cfg world frame site.request site.tail
    ⟨1,site.child.data,site.child.journal,0,site.child.work⟩ site.child.debit site.child.debit
    site.fork site.known site.gasSchema site.callSchema site.gasOp site.callOp site.shape
    site.room site.depth site.input site.output (Nat.le_refl _) (by have := site.child.small; omega)
    site.child.funded

theorem PolicySite.unpaid (site : PolicySite cfg world frame) (fuel gas : Nat) (word : gas < 2^256)
    (short : gas < site.debit) :
    ∃ result, run (fuel+site.child.work+2) cfg world {frame with gas} = .ok result ∧
      result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0 := by
  let request : Request := {site.request with gas := BitVec.ofNat 256 (gas-2)}
  let caller := MessageBoundary.afterGas {frame with gas}
  let fee := charge cfg site.request world
  have space : frame.stack.length < 1024 := by
    have room := site.room
    simp [site.shape, Request.args]
    omega
  have gasAction := MessageBoundary.sample cfg world {frame with gas} site.gasOp site.gasSchema space
  change instruction cfg world {frame with gas} = (if gas < 2 then stepExhausted world
    else .ok (.next world caller)) at gasAction
  by_cases gasShort : gas < 2
  · rw [show fuel+site.child.work+2 = (fuel+site.child.work+1)+1 by omega,
      run_done (fuel+site.child.work+1) (by simpa only [gasShort, ite_true, stepExhausted] using gasAction)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  rw [show fuel+site.child.work+2 = (fuel+site.child.work+1)+1 by omega,
      run_next (fuel+site.child.work+1) (by simpa only [gasShort, ite_false] using gasAction)]
  obtain ⟨within,_⟩ := List.getElem?_eq_some_iff.mp site.callOp
  have shape : caller.stack = request.gas :: (request.args ++ site.tail) := by
    simp [caller, MessageBoundary.afterGas, request, Request.args, site.shape]
  have issued := prepare cfg caller world request site.tail frame.code.length
    (pushValue caller.code caller.pc) (validJump caller.code)
    site.fork site.known site.callSchema within shape (by have := site.room; omega) site.input site.output
  have fetched : instruction cfg world caller =
      instructionWithImage cfg world caller frame.code.length 241
        (pushValue caller.code caller.pc) (validJump caller.code) := by
    change instructionWithImage cfg world caller frame.code.length
      (frame.code[frame.pc+1]?.getD 0) (pushValue caller.code caller.pc) (validJump caller.code) = _
    rw [site.callOp]
    rfl
  let parent := {frame with pc := frame.pc+2, stack := site.tail, gas := gas-2-fee}
  let signal := Step.call (request.message frame.memory) 0 0 request.gas.toNat
    (destination request world) (entered request world) parent
  have exactAction : instruction cfg world caller =
      if gas-2 < fee then stepExhausted world else .ok signal := by
    rw [fetched, issued]
    rfl
  by_cases parentShort : gas-2 < fee
  · have terminal := run_done (fuel+site.child.work)
      (by simpa only [parentShort, ite_true, stepExhausted] using exactAction)
    rw [show fuel+site.child.work+1 = (fuel+site.child.work)+1 by omega, terminal]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  have feeEq : site.debit = 2+fee+site.child.debit := rfl
  let supplied := gas-2-fee
  have childShort : supplied < site.child.debit := by dsimp [supplied]; omega
  have cap : supplied/64 = 0 := by have := site.child.small; omega
  have requestGas : request.gas.toNat = gas-2 := by
    simp [request, Nat.mod_eq_of_lt (by omega : gas-2 < 2^256)]
  have forwarded : Calls.forwardGas cfg.fork parent.gas request.gas.toNat
      (Calls.hasValue (request.message frame.memory)) = some ⟨supplied,supplied⟩ := by
    rw [forward_eq cfg site.fork]
    have covered : supplied ≤ gas-2 := Nat.sub_le ..
    simp only [forward, show parent.gas = supplied from rfl, requestGas,
      cap, Nat.sub_zero, Nat.min_eq_right covered]
  have admitted : (decide (parent.environment.depth ≥ 1024) ||
      (((request.message frame.memory).kind == .call || (request.message frame.memory).kind == .callcode) &&
       (account (entered request world) parent.environment.address).balance.ult
         (request.message frame.memory).value)) = false := by
    simp [parent, Request.message, Nat.not_le_of_gt site.depth, BitVec.ult]
  obtain ⟨spent, spentLt, response⟩ := site.child.short fuel supplied childShort
  let resumed := {frame with pc := frame.pc+2, stack := 0 :: site.tail, returnData := [], gas := 0}
  have emptyWrite : writeBytes frame.memory 0 [] = frame.memory :=
    writeBytes_existing _ _ _ (readBytes_zero _ _)
  have checkpoint : warmAddress (entered request world) (request.message frame.memory).destination =
      entered request world := MIR.CallDebit.warmTwice world _
  have child : executeCall (run (fuel+site.child.work) cfg) cfg (entered request world) parent.environment
      (request.message frame.memory) (destination request world) supplied =
      .ok ⟨0,[],entered request world,0,spent⟩ := response
  have zeroGas : parent.gas-supplied = 0 := Nat.sub_self supplied
  have advanced : advance cfg (run (fuel+site.child.work) cfg) signal =
      .ok (.inr (spent,entered request world,resumed)) := by
    simp only [signal, advance, admitted, Bool.false_eq_true, ite_false, forwarded,
      checkpoint, child, List.take_zero,
      Bind.bind, Except.bind, Pure.pure, Except.pure, zeroGas, Nat.add_zero]
    simp [parent, resumed, emptyWrite]
  have overflow : ¬ 1024 < site.tail.length+1+1 := by have := site.room; omega
  have exhausted : instruction cfg (entered request world) resumed =
      stepExhausted (entered request world) := by
    simp [resumed, instruction, instructionWithImage, site.sizeOp, site.sizeSchema,
      Nat.not_le_of_gt (List.getElem?_eq_some_iff.mp site.sizeOp).1,
      pureOp, overflow]
  rw [show fuel+site.child.work+1 = (fuel+site.child.work)+1 by omega,
    GasTrace.run_signal (fuel+site.child.work) (by simpa only [parentShort, ite_false] using exactAction), advanced]
  simp only [Bind.bind, Except.bind]
  have tailFuel : fuel+site.child.work-spent = (fuel+site.child.work-spent-1)+1 := by omega
  rw [tailFuel, run_done _ exhausted]
  exact ⟨_,rfl,rfl,rfl,rfl⟩

private def returnTrueSite (site : Site cfg world frame) : PolicySite cfg world frame where
  request := site.request
  tail := site.tail
  fork := site.fork
  known := site.known
  gasSchema := site.gasSchema
  callSchema := site.callSchema
  sizeSchema := site.sizeSchema
  gasOp := site.gasOp
  callOp := site.callOp
  sizeOp := site.sizeOp
  shape := site.shape
  room := site.room
  depth := site.depth
  input := site.input
  output := site.output
  child := {
    debit := 16
    work := 6
    data := wordBytes 1
    journal := entered site.request world
    small := by decide
    funded := fun fuel gas paid => by
      let checkpoint := entered site.request world
      let target := destination site.request world
      have code : target = ⟨site.request.destination.setWidth 160,CallRefinement.returnTrueCode,false⟩ :=
        congrArg (fun bytes => (⟨site.request.destination.setWidth 160,bytes,false⟩ : ExecutionCode)) site.code
      change executeCall (run (fuel+6) cfg) cfg checkpoint frame.environment
        (site.request.message frame.memory) target gas = _
      rw [code]
      simp [executeCall, site.known, Request.message, Nat.not_le_of_gt site.depth, site.ordinary,
        BitVec.ult, transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
      have child := CallRefinement.returnTrueRun cfg checkpoint
        {(Calls.childEnvironment frame.environment (site.request.message frame.memory)) with
          codeAddress := site.request.destination.setWidth 160}
        fuel gas site.push site.zero site.store site.returnOp paid
      erw [child]
      rfl
    short := fun fuel gas short => by
      obtain ⟨spent, limit, response⟩ := CallPolicy.token_exhausted cfg (entered site.request world)
        frame.environment (site.request.destination.setWidth 160) (site.request.payload frame.memory)
        fuel gas site.known site.depth site.ordinary site.push site.zero site.store site.returnOp short
      have code : destination site.request world =
          ⟨site.request.destination.setWidth 160,CallRefinement.returnTrueCode,false⟩ :=
        congrArg (fun bytes => (⟨site.request.destination.setWidth 160,bytes,false⟩ : ExecutionCode)) site.code
      exact ⟨spent, by omega, by rw [code]; exact response⟩
  }

theorem paid (site : Site cfg world frame) :
    FundedTrace cfg world frame (entered site.request world) site.returned 8 site.debit site.debit :=
  (returnTrueSite site).paid

theorem unpaid (site : Site cfg world frame) (fuel gas : Nat) (word : gas < 2^256)
    (short : gas < site.debit) :
    ∃ result, run (fuel+8) cfg world {frame with gas} = .ok result ∧
      result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0 := by
  simpa only [returnTrueSite, Nat.reduceAdd, Nat.add_assoc] using
    (returnTrueSite site).unpaid fuel gas word short

/-- A bound STOP preserves the gas of the returned parent. -/
theorem stop (cfg : Config) (world : Journal) (frame : Frame)
    (opcode : frame.code[frame.pc]? = some 0)
    (schema : available cfg 0 = ⟨true,0,0,0,0⟩)
    (room : frame.stack.length ≤ 1024) (gas : Nat) :
    instruction cfg world {frame with gas} = .ok (.done ⟨.success,[],world,gas,0⟩) := by
  simp [instruction, instructionWithImage, opcode, schema,
    Nat.not_le_of_gt (List.getElem?_eq_some_iff.mp opcode).1, pureOp, Nat.not_lt.mpr room]

/-- Compose the priced encoder, sampled repayment and priced parent suffix.
Each shortfall halts the parent. The funded path keeps the journal and exact
remaining balance of the reached STOP. -/
theorem parent_exit {cfg : Config} {startWorld repayWorld endWorld : Journal}
    {start repay last : Frame} {preCount preDebit postCount postDebit : Nat}
    (prelude : MeteredPrefix cfg startWorld start repayWorld repay preCount preDebit)
    (site : Site cfg repayWorld repay)
    (suffix : MeteredPrefix cfg (entered site.request repayWorld) site.returned endWorld
      last postCount postDebit)
    (halt : ∀ gas, instruction cfg endWorld {last with gas} = .ok (.done ⟨.success,[],endWorld,gas,0⟩))
    (fuel gas : Nat) (word : gas < 2^256) :
    let debit := preDebit+site.debit+postDebit
    let execution := run (fuel+1+postCount+8+preCount) cfg startWorld {start with gas}
    if gas < debit then
      ∃ result, execution = .ok result ∧ result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else execution = .ok ⟨.success,[],endWorld,gas-debit,1+postCount+8+preCount⟩ := by
  dsimp only
  by_cases preShort : gas < preDebit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas,_⟩ := prelude.unpaid (fuel+1+postCount+8) gas preShort
    exact ⟨result,ran,stop,data,gas⟩
  rw [prelude.paid (fuel+1+postCount+8) gas (by omega)]
  by_cases repayShort : gas-preDebit < site.debit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas⟩ :=
      unpaid site (fuel+1+postCount) (gas-preDebit) (by omega) repayShort
    rw [ran]
    exact ⟨_,rfl,stop,data,gas⟩
  rw [(paid site).run (fuel+1+postCount) (gas-preDebit) (by omega) (by omega)]
  by_cases postShort : gas-preDebit-site.debit < postDebit
  · have total : gas < preDebit+site.debit+postDebit := by omega
    simp only [total, ite_true]
    obtain ⟨result,ran,stop,data,gas,_⟩ :=
      suffix.unpaid (fuel+1) (gas-preDebit-site.debit) postShort
    rw [ran]
    exact ⟨_,rfl,stop,data,gas⟩
  · have total : ¬ gas < preDebit+site.debit+postDebit := by omega
    rw [ite_eq_right total, suffix.paid_halt (fun rest => ⟨.success,[],endWorld,rest,0⟩)
      halt fuel (gas-preDebit-site.debit) (by omega)]
    simp [Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map, Nat.sub_sub]

end SolarTV.EVM.FlashRepayment
