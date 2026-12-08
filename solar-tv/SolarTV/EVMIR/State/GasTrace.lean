import SolarTV.EVMIR.State.MeteredPrefix
import SolarTV.State.MemoryLaws
import SolarTV.EVMIR.State.StorageAccess

/-! Exact EVM gas accounting up to an optional instruction boundary. Calls and
creations run their children before resuming the caller, so the prefix includes
unused child gas, returndata, reentrant state changes and failures. The work counter
is evaluator fuel. It is separate from the charged EVM gas. -/

namespace SolarTV.EVM.State.GasTrace
open EvmRules SolarTV.Execution

structure MessageDebit where
  prepared : Nat
  requested : Nat
  charged : Nat
  supplied : Nat
  returned : Nat
  deriving DecidableEq

/-- The prepared message and resumed observations bind a gas debit to its
operands, resolved child code, and result. Private output offsets can differ
between the physical and logical parent. -/
structure CallEvent where
  message : Calls.Message
  codeAddress : Address
  code : List Byte
  delegated : Bool
  requested : Nat
  outputSize : Nat
  prepared : Nat
  flag : Word
  data : List Byte
  deriving DecidableEq

structure CreationEvent where
  salt : Option Word
  value : Word
  initcode : List Byte
  prepared : Nat
  forwarded : Option Nat
  result : Word
  data : List Byte
  deriving DecidableEq

inductive StateEvent where
  | storage (access : StorageAccess) (result : Option Word) (refund : Int)
  | log (emitted : Option World.Log)
  | creation (event : CreationEvent)
  deriving DecidableEq

structure Debit where
  pc : Nat
  opcode : Byte
  before : Nat
  after : Nat
  message : Option MessageDebit
  call : Option CallEvent
  sample : Option Word
  state : Option StateEvent
  stopped : Option Stop
  deriving DecidableEq

def Debit.net (row : Debit) : Int := (row.before : Int) - row.after

inductive Exit where
  | reached (remainingWork : Nat) (world : Journal) (frame : Frame) (work : Nat)
  | halted (result : Result)
  deriving DecidableEq

def Exit.gas : Exit → Nat
  | .reached _ _ frame _ => frame.gas
  | .halted result => result.gas

def Exit.at (target : Nat) : Exit → Prop
  | .reached _ _ frame _ => frame.pc = target
  | .halted _ => True

def Exit.atCut (cut : Frame → Bool) : Exit → Prop
  | .reached _ _ frame _ => cut frame = true
  | .halted _ => True

def Exit.addWork (work : Nat) : Exit → Exit
  | .reached remaining world frame spent => .reached remaining world frame (spent+work)
  | .halted result => .halted {result with work := result.work+work}

def Exit.resume (cfg : Config) : Exit → Run
  | .reached remaining world frame spent => do
    let result ← run remaining cfg world frame
    return {result with work := result.work+spent}
  | .halted result => .ok result

theorem Exit.resume_addWork (cfg : Config) (work : Nat) (exit : Exit) :
    (exit.addWork work).resume cfg = (exit.resume cfg).map (fun result =>
      {result with work := result.work+work}) := by
  cases exit with
  | halted result => rfl
  | reached remaining world frame spent =>
    cases result : run remaining cfg world frame <;> simp [Exit.addWork,Exit.resume,result,Except.map,
      Bind.bind,Except.bind,Pure.pure,Except.pure, Nat.add_assoc]

structure Report where
  exit : Exit
  debits : List Debit
  deriving DecidableEq

def callEvent (signal : Step) (next : Frame) : Option CallEvent := do
  let .call message _ size requested code _ parent := signal | none
  return ⟨message, code.address, code.bytes, code.delegated, requested, size, parent.gas,
    next.stack.headD 0, next.returnData⟩

private def stateEvent (cfg : Config) (op : Byte) (world : Journal) (frame : Frame) (signal : Step)
    (next : Option (Journal × Frame)) : Option StateEvent :=
  if let some access := StorageAccess.decode op.toNat frame.environment.address frame.stack then
    let output := if access.written.isNone then next.bind (fun pair => pair.2.stack.head?) else none
    let refund := (next.map (fun pair => pair.1.refund-world.refund)).getD 0
    some (.storage access output refund)
  else if 0xa0 ≤ op.toNat && op.toNat ≤ 0xa4 then
    some (.log (next.bind (fun pair => pair.1.logs.getLast?)))
  else do
    let .create salt value initcode world parent := signal | none
    let (_,resumed) ← next
    let creator := account world parent.environment.address
    let forwarded :=
      if parent.environment.depth ≥ 1024 || creator.balance.ult value || creator.nonce ≥ 2^64-1
      then none
      else some (if cfg.fork.atLeast .tangerineWhistle then parent.gas-parent.gas/64 else parent.gas)
    return .creation ⟨salt,value,initcode,parent.gas,forwarded,resumed.stack.headD 0,resumed.returnData⟩

/-- Recover the gas returned by a child from the priced parent frame and
the actual continuation. A depth or funds rejection has no forwarded budget. -/
def callDebit (cfg : Config) (signal : Step) (after : Nat) : Option MessageDebit := do
  let .call message _ _ requested _ world parent := signal | none
  if parent.environment.depth ≥ 1024 ||
      ((message.kind == .call || message.kind == .callcode) &&
        (account world parent.environment.address).balance.ult
          message.value) then none else
  let budget ← Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message)
  return ⟨parent.gas,requested,budget.charged,budget.supplied,after-(parent.gas-budget.charged)⟩

/-- For a forwarded message, the reported unused gas is the actual amount
returned by the child, including when the child reverts or exhausts its gas. -/
theorem returnedGas (cfg : Config) (execute : ChildExecutor)
    (message : Calls.Message) (outOffset outSize requested : Nat) (code : ExecutionCode)
    (world : Journal) (parent : Frame) (child : MessageOutcome) (budget : Calls.Budget)
    (admitted : (decide (parent.environment.depth ≥ 1024) ||
      ((message.kind == .call || message.kind == .callcode) &&
       (account world parent.environment.address).balance.ult
        message.value)) = false)
    (forwarded : Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message) = some budget)
    (executed : executeCall execute cfg (warmAddress world message.destination)
      parent.environment message code budget.supplied = .ok child) :
    let signal := Step.call message outOffset outSize requested code world parent
    (advance cfg execute signal).map (fun
      | .inl _ => none
      | .inr (_,_,next) => callDebit cfg signal next.gas) =
      .ok (some ⟨parent.gas,requested,budget.charged,budget.supplied,child.gas⟩) := by
  simp only [advance,callDebit,admitted,Bool.false_eq_true,ite_false,forwarded,executed,
    Bind.bind,Except.bind,Pure.pure,Except.pure,Except.map,Nat.add_sub_cancel_left,Option.bind_some]

/-- A forwarded message with an empty output interval leaves caller memory
unchanged. The child still controls returndata, the journal and unused gas. -/
theorem advance_noOutput (cfg : Config) (execute : ChildExecutor)
    (message : Calls.Message) (offset requested : Nat) (code : ExecutionCode)
    (world : Journal) (parent : Frame) (budget : Calls.Budget)
    (admitted : (decide (parent.environment.depth ≥ 1024) ||
      ((message.kind == .call || message.kind == .callcode) &&
       (account world parent.environment.address).balance.ult message.value)) = false)
    (forwarded : Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message) = some budget) :
    advance cfg execute (.call message offset 0 requested code world parent) = (do
      let child ← executeCall execute cfg (warmAddress world message.destination)
        parent.environment message code budget.supplied
      return .inr (child.work, child.world, {parent with
        stack := child.value :: parent.stack
        returnData := child.data
        gas := parent.gas - budget.charged + child.gas})) := by
  have memory : writeBytes parent.memory offset [] = parent.memory :=
    writeBytes_existing _ _ _ (readBytes_zero _ _)
  simp only [advance, admitted, Bool.false_eq_true, ite_false, forwarded, List.take_zero, memory]

/-- Expose a checked instruction signal while retaining the ordinary executor
and its work accounting for any child. -/
theorem run_signal (fuel : Nat) {cfg : Config} {world : Journal} {frame : Frame} {signal : Step}
    (issued : instruction cfg world frame = .ok signal) :
    run (fuel+1) cfg world frame = (do
      match ← advance cfg (run fuel cfg) signal with
      | .inl result => return {result with work := result.work+1}
      | .inr (spent,nextWorld,nextFrame) =>
        let result ← run (fuel-spent) cfg nextWorld nextFrame
        return {result with work := result.work+spent+1}) := by
  simp only [run, issued, Bind.bind, Except.bind] <;> rfl

/-- The cut itself executes no instruction. Child evaluation uses the same
executor and work accounting as the full bytecode interpreter. -/
def toCut (cfg : Config) (atCut : Frame → Bool) (fuel : Nat) (world : Journal) (frame : Frame) :
    Except String Report := do
  if atCut frame then
    return ⟨.reached fuel world frame 0,[]⟩
  match fuel with
  | 0 => .error "world instruction/depth evaluation limit"
  | work+1 =>
    let signal ← instruction cfg world frame
    let op := (frame.code[frame.pc]?).getD 0
    match ← advance cfg (run work cfg) signal with
    | .inl result =>
      return ⟨.halted {result with work := result.work+1},
        [⟨frame.pc,op,frame.gas,result.gas,callDebit cfg signal result.gas,none,none,
          stateEvent cfg op world frame signal none,some result.stop⟩]⟩
    | .inr (spent,nextWorld,next) =>
      let rest ← toCut cfg atCut (work-spent) nextWorld next
      let sample := if op == 0x5a then next.stack.head? else none
      return ⟨rest.exit.addWork (spent+1),
        ⟨frame.pc,op,frame.gas,next.gas,callDebit cfg signal next.gas,
          callEvent signal next,sample,stateEvent cfg op world frame signal (some (nextWorld,next)),none⟩ :: rest.debits⟩
termination_by fuel
decreasing_by omega

def toBoundary (cfg : Config) (target : Nat) (fuel : Nat) (world : Journal) (frame : Frame) :
    Except String Report :=
  toCut cfg (fun current => current.pc == target) fuel world frame

/-- Resuming a reached cut, or consuming a terminal result, is equivalent
to uninterrupted execution, even when arbitrary children call back. -/
theorem resume_cut (cfg : Config) (atCut : Frame → Bool) (fuel : Nat) (world : Journal) (frame : Frame) :
    ((toCut cfg atCut fuel world frame) >>= fun report => report.exit.resume cfg) =
      run fuel cfg world frame := by
  induction fuel using Nat.strongRecOn generalizing world frame with
  | ind fuel ih =>
    rw [toCut.eq_def]
    by_cases cut : atCut frame = true
    · simp only [cut,ite_true,Bind.bind,Except.bind,Exit.resume]
      cases result : run fuel cfg world frame <;>
        simp [result,Pure.pure,Except.pure]
    · have missed : atCut frame = false := by cases h : atCut frame <;> simp_all
      simp only [missed, Bool.false_eq_true, ite_false]
      cases fuel with
      | zero => simp [run,Bind.bind,Except.bind]
      | succ work =>
        rw [run]
        cases op : instruction cfg world frame with
        | error _ => rfl
        | ok signal =>
          simp only [Bind.bind,Except.bind]
          cases act : advance cfg (run work cfg) signal with
          | error _ => rfl
          | ok effect =>
            cases effect with
            | inl terminal => simp [Exit.resume,Pure.pure,Except.pure]
            | inr pending =>
              obtain ⟨spent,nextWorld,next⟩ := pending
              have step := ih (work-spent) (by omega) nextWorld next
              cases found : toCut cfg atCut (work-spent) nextWorld next with
              | error _ =>
                simp only [found,Bind.bind,Except.bind] at step ⊢
                simp [← step]
              | ok rest =>
                simp only [found,Bind.bind,Except.bind] at step ⊢
                simp only [Pure.pure,Except.pure]
                rw [Exit.resume_addWork, ← step]
                cases rest.exit.resume cfg <;> simp [Except.map,Nat.add_assoc]

theorem resume_until (cfg : Config) (target fuel : Nat) (world : Journal) (frame : Frame) :
    ((toBoundary cfg target fuel world frame) >>= fun report => report.exit.resume cfg) =
      run fuel cfg world frame :=
  resume_cut cfg (fun current => current.pc == target) fuel world frame

/-- Sum of exact instruction debits plus the available gas equals the ABI
frame's starting gas. Signed debits preserve credits such as value stipends. -/
theorem cut_accounted (cfg : Config) (atCut : Frame → Bool) (fuel : Nat) (world : Journal) (frame : Frame)
    (report : Report) (checked : toCut cfg atCut fuel world frame = .ok report) :
    report.exit.atCut atCut ∧
      (report.debits.map Debit.net).sum + (report.exit.gas : Int) = (frame.gas : Int) := by
  induction fuel using Nat.strongRecOn generalizing world frame report with
  | ind fuel ih =>
    rw [toCut.eq_def] at checked
    by_cases cut : atCut frame = true
    · simp only [cut,ite_true,Pure.pure,Except.pure,Except.ok.injEq] at checked
      rw [← checked]
      simp [Exit.gas,Exit.atCut,cut]
    · have missed : atCut frame = false := by cases h : atCut frame <;> simp_all
      simp only [missed, Bool.false_eq_true, ite_false] at checked
      cases fuel with
      | zero => contradiction
      | succ work =>
        cases op : instruction cfg world frame with
        | error _ => simp [op,Bind.bind,Except.bind] at checked
        | ok signal =>
          simp only [op,Bind.bind,Except.bind] at checked
          cases act : advance cfg (run work cfg) signal with
          | error _ => simp [act] at checked
          | ok effect =>
            simp only [act] at checked
            cases effect with
            | inl terminal =>
              simp only [Pure.pure,Except.pure,Except.ok.injEq] at checked
              rw [← checked]
              simp [Debit.net,Exit.gas,Exit.atCut]
            | inr pending =>
              obtain ⟨spent,nextWorld,next⟩ := pending
              cases found : toCut cfg atCut (work-spent) nextWorld next with
              | error _ => simp [found] at checked
              | ok rest =>
                have tail := ih (work-spent) (by omega) nextWorld next rest found
                simp only [found,Pure.pure,Except.pure,Except.ok.injEq] at checked
                rw [← checked]
                obtain ⟨atCut,balanced⟩ := tail
                constructor
                · cases h : rest.exit <;>
                    simp [Exit.atCut,Exit.addWork,h] at atCut ⊢ <;> exact atCut
                · cases h : rest.exit <;>
                    simp [Debit.net,Exit.gas,Exit.addWork,h] at balanced ⊢ <;> omega

theorem until_accounted (cfg : Config) (target fuel : Nat) (world : Journal) (frame : Frame)
    (report : Report) (checked : toBoundary cfg target fuel world frame = .ok report) :
    report.exit.at target ∧
      (report.debits.map Debit.net).sum + (report.exit.gas : Int) = (frame.gas : Int) := by
  obtain ⟨atCut,balanced⟩ := cut_accounted cfg (fun current => current.pc == target)
    fuel world frame report checked
  refine ⟨?_,balanced⟩
  cases reached : report.exit with
  | halted _ => trivial
  | reached _ _ _ _ => simpa [reached, Exit.at, Exit.atCut] using atCut

end SolarTV.EVM.State.GasTrace
