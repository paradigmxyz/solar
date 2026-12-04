-- The regression driver supplies the compiler image, decoded MIR and checked paths.
open SolarTV EvmRules Execution EVM.State MIR.InternalCallComposition

namespace ChangingRecursion

def word (n : Nat) : Word := BitVec.ofNat 256 n

def result : Nat → Word
  | 0 => baseWord
  | n+1 => result n + word (n+1)

def scalar (value : Word) : MIR.State.Value := .scalar ⟨256,value⟩

def flag (value : BitVec 1) : MIR.State.Value := .scalar ⟨1,value⟩

def mirCfg (env : World.Environment) : MIR.State.Config :=
  {fork := .cancun, environment := env, context := cfg.block, entry := true,
    available := [0x35,0x03,0x01,0x52]}

def frame (journal : Journal) (arguments : List MIR.State.Value) : MIR.State.Frame :=
  {world := journal, memory := [], arguments}

def physical (env : World.Environment) (pc : Nat) (stack : List Word) : Frame :=
  ⟨env,image,pc,stack,[],[],0⟩

structure Activation where
  n : Nat
  ret : Word
  tail : List Word
  cursor : MIR.State.Cursor
  callerFrame : MIR.State.Frame
  slot : Nat
  older : List MIR.State.Continuation
  valid : ret.toNat ∈ code.jumps 0
  capacity : 2*n + tail.length ≤ 1019
  depth : n + older.length + 1 < 128

def Activation.continuation (a : Activation) : MIR.State.Continuation :=
  ⟨a.cursor,a.callerFrame,some a.slot,.word 256⟩

def entered (env : World.Environment) (journal : Journal) (a : Activation) : Cut :=
  ⟨⟨{function := 1}, a.continuation :: a.older, frame journal [scalar (word a.n)]⟩,
    physical env helperPC (a.ret :: word a.n :: a.tail)⟩

def returned (env : World.Environment) (journal : Journal) (a : Activation) : Cut :=
  let caller := {frame journal a.callerFrame.arguments with
    locals := MIR.State.put a.callerFrame.locals a.slot (scalar (result a.n))}
  ⟨⟨a.cursor,a.older,caller⟩,physical env a.ret.toNat (result a.n :: a.tail)⟩

def descend (journal : Journal) (a : Activation) (positive : 0 < a.n) : Activation where
  n := a.n-1
  ret := recursiveAddress
  tail := a.ret :: word a.n :: a.tail
  cursor := {function := 1, block := 1, next := 2, entered := true, predecessor := some 0}
  callerFrame := {frame journal [scalar (word a.n)] with
    locals := [(4,scalar (word (a.n-1))),(2,flag 1)]}
  slot := 5
  older := a.continuation :: a.older
  valid := by decide +kernel
  capacity := by have := a.capacity; simp; omega
  depth := by have := a.depth; simp; omega

private theorem nonzero (a : Activation) (positive : 0 < a.n) : word a.n ≠ 0 := by
  intro zero
  have bits := congrArg BitVec.toNat zero
  have fits : a.n < 2^256 := by have := a.depth; omega
  simp [word,Nat.mod_eq_of_lt fits] at bits
  omega

private theorem decrement (a : Activation) (positive : 0 < a.n) :
    Evm.sub (word a.n) 1 = word (a.n-1) := by
  unfold Evm.sub word
  exact BitVec.ofNat_sub_ofNat_of_le _ _ (by decide) positive

private theorem addReturned (a : Activation) (positive : 0 < a.n) :
    result (a.n-1) + word a.n = result a.n := by
  cases h : a.n with
  | zero => omega
  | succ n => rw [result]; simp

def bodyCursor (block next : Nat) (entered : Bool := true) : MIR.State.Cursor :=
  {function := 1,block,next,entered,predecessor := if block = 0 then none else some 0}

def machine (journal : Journal) (a : Activation) (cursor : MIR.State.Cursor)
    (locals : List (Nat × MIR.State.Value)) : MIR.State.Machine :=
  ⟨cursor,a.continuation :: a.older,{frame journal [scalar (word a.n)] with locals}⟩

macro "mirStep" state:term : tactic => `(tactic|
  refine MIR.State.Prefix.step (after := $state) (extra := 0) ?_ ?_ <;> try (intros; rfl))

private theorem baseMir (env : World.Environment) (journal : Journal) (a : Activation)
    (zero : a.n = 0) :
    MIR.State.Prefix (mirCfg env) functions (entered env journal a).mir (returned env journal a).mir 5 := by
  mirStep (machine journal a (bodyCursor 0 0) [])
  mirStep (machine journal a (bodyCursor 0 1) [(2,flag 0)])
  · intro budget _
    simp [machine, bodyCursor, word, zero]
    rfl
  mirStep (machine journal a (bodyCursor 2 0 false) [(2,flag 0)])
  mirStep (machine journal a (bodyCursor 2 0) [(2,flag 0)])
  mirStep (returned env journal a).mir
  · intro budget _
    simp only [returned, zero, result]
    rfl
  exact .done _

private theorem descendMir (env : World.Environment) (journal : Journal) (a : Activation)
    (positive : 0 < a.n) : MIR.State.Prefix (mirCfg env) functions (entered env journal a).mir
      (entered env journal (descend journal a positive)).mir 6 := by
  have nz := nonzero a positive
  have dec := decrement a positive
  have room : ¬ a.older.length + 2 ≥ 128 := by have := a.depth; omega
  mirStep (machine journal a (bodyCursor 0 0) [])
  mirStep (machine journal a (bodyCursor 0 1) [(2,flag 1)])
  · intro budget _
    change Except.ok (MIR.State.Transition.next 0 (machine journal a (bodyCursor 0 1)
      [(2,flag (if word a.n = 0 then 0 else 1))])) = _
    simp only [nz, ite_false]
  mirStep (machine journal a (bodyCursor 1 0 false) [(2,flag 1)])
  mirStep (machine journal a (bodyCursor 1 0) [(2,flag 1)])
  mirStep (machine journal a (bodyCursor 1 1) [(4,scalar (word (a.n-1))),(2,flag 1)])
  · intro budget _
    change Except.ok (MIR.State.Transition.next 0 (machine journal a (bodyCursor 1 1)
      [(4,scalar (Evm.sub (word a.n) 1)),(2,flag 1)])) = _
    rw [dec]
  mirStep (entered env journal (descend journal a positive)).mir
  · intro budget _
    simp [MIR.State.transition, machine, bodyCursor, Activation.continuation, entered, descend,
      functions, MIR.State.function, MIR.State.required, MIR.State.readValue, MIR.State.Value.fits,
      MIR.State.callSignature, MIR.State.ValueType.same, MIR.State.start, MIR.State.typedWords,
      MIR.State.next, MIR.State.advance, frame, scalar, mirCfg, List.mapM, List.mapM.loop,
      Bind.bind, Except.bind, Pure.pure, Except.pure, room] <;> rfl
  exact .done _

private theorem resumeMir (env : World.Environment) (journal : Journal) (a : Activation)
    (positive : 0 < a.n) : MIR.State.Prefix (mirCfg env) functions
      (returned env journal (descend journal a positive)).mir (returned env journal a).mir 2 := by
  have summed := addReturned a positive
  mirStep (machine journal a (bodyCursor 1 3)
    [(6,scalar (result a.n)),(5,scalar (result (a.n-1))),(4,scalar (word (a.n-1))),(2,flag 1)])
  · intro budget _
    change Except.ok (MIR.State.Transition.next 0 (machine journal a (bodyCursor 1 3)
      [(6,scalar (result (a.n-1) + word a.n)),(5,scalar (result (a.n-1))),
        (4,scalar (word (a.n-1))),(2,flag 1)])) = _
    rw [summed]
  mirStep (returned env journal a).mir
  exact .done _

def costs (n : Nat) : Cost := ⟨5 + 8*n,9 + 17*n,36 + 62*n⟩

def contract (env : World.Environment) (journal : Journal) : Contract Activation :=
  ⟨Activation.n,entered env journal,returned env journal,fun a => costs a.n⟩

private theorem checkedBody (env : World.Environment) (journal : Journal) (a : Activation) :
    Body (mirCfg env) functions cfg (contract env journal) a.n
      (entered env journal a) (returned env journal a) (costs a.n) := by
  have capacity : a.tail.length ≤ 1019 := by have := a.capacity; omega
  by_cases zero : a.n = 0
  · have checked : Segment (mirCfg env) functions cfg (entered env journal a)
        (returned env journal a) ⟨5,9,36⟩ := by
      refine ⟨baseMir env journal a zero,?_⟩
      simpa [Base.initialFrame,physical,entered,returned,frame,memory0,zero,result,word,helperPC] using
        Base.group0 env journal (fun _ => 0) a.ret a.tail capacity a.valid
    simpa [costs,zero] using
      (Body.straight (contract := contract env journal) (parentRank := a.n) checked)
  · have positive : 0 < a.n := Nat.pos_of_ne_zero zero
    let child := descend journal a positive
    have guard : MIR.compare .ne (word a.n) 0#256 = 1 := by
      simpa [MIR.compare] using nonzero a positive
    have ranked := DiscoveredRank.decreases (word a.n) guard
    have nextWord : MIR.eval .sub (word a.n) 1 = word (a.n-1) := decrement a positive
    rw [nextWord] at ranked
    have fits : a.n < 2^256 := by have := a.depth; omega
    have childFits : a.n-1 < 2^256 := by omega
    have smaller : child.n < a.n := by
      simpa [child, descend, word, Nat.mod_eq_of_lt fits, Nat.mod_eq_of_lt childFits] using ranked
    have enter : Segment (mirCfg env) functions cfg (entered env journal a)
        (entered env journal child) ⟨6,11,41⟩ := by
      refine ⟨descendMir env journal a positive,?_⟩
      have path := Descend.group0 env journal (fun _ => word a.n) a.ret a.tail capacity (nonzero a positive)
      change MeteredPrefix cfg journal (physical env helperPC (a.ret :: word a.n :: a.tail)) journal
        (physical env helperPC (recursiveAddress :: Evm.sub (word a.n) 1 :: a.ret :: word a.n :: a.tail)) 11 41 at path
      rw [decrement a positive] at path
      exact path
    have resume : Segment (mirCfg env) functions cfg (returned env journal child)
        (returned env journal a) ⟨2,6,21⟩ := by
      refine ⟨resumeMir env journal a positive,?_⟩
      let args := fun index : Nat => if index = 0 then word a.n else result (a.n-1)
      have order : Evm.add (word a.n) (result (a.n-1)) = result a.n := by
        simpa [Evm.add,BitVec.add_comm] using addReturned a positive
      simpa [Resume.initialFrame,physical,returned,frame,child,descend,memory0,args,order] using
        Resume.group0 env journal args a.ret a.tail capacity a.valid
    have composed := Body.call (contract := contract env journal) (child := child)
      (parentRank := a.n) smaller enter (Body.straight resume)
    have price : (⟨6,11,41⟩ : Cost).add ((costs child.n).add ⟨2,6,21⟩) = costs a.n := by
      simp only [Cost.add,costs,child,descend]
      congr 1 <;> omega
    exact price ▸ composed

theorem nested (env : World.Environment) (journal : Journal) (a : Activation) :
    Segment (mirCfg env) functions cfg (entered env journal a) (returned env journal a) (costs a.n) :=
  compose (contract env journal) (checkedBody env journal) a

def startCut (env : World.Environment) (journal : Journal) : Cut :=
  ⟨⟨{function := entry},[],frame journal []⟩,physical env 0 []⟩

def rootActivation (journal : Journal) (n : Nat) (depth : n+1 < 128) : Activation where
  n := n
  ret := outerAddress
  tail := []
  cursor := {function := entry,next := 2,entered := true}
  callerFrame := {frame journal [] with locals := [(1,scalar (word n))]}
  slot := 2
  older := []
  valid := by decide +kernel
  capacity := by simp; omega
  depth := depth

private theorem rootEntry (env : World.Environment) (journal : Journal) (n : Nat)
    (depth : n+1 < 128) (input : readWord env.input 0 = word n) :
    Segment (mirCfg env) functions cfg (startCut env journal)
      (entered env journal (rootActivation journal n depth)) ⟨3,5,19⟩ := by
  constructor
  · mirStep (⟨{function := entry,entered := true},[],frame journal []⟩ : MIR.State.Machine)
    mirStep (⟨{function := entry,next := 1,entered := true},[],
      {frame journal [] with locals := [(1,scalar (word n))]}⟩ : MIR.State.Machine)
    · intro budget _
      change Except.ok (MIR.State.Transition.next 0 ⟨{function := entry,next := 1,entered := true},[],
        {frame journal [] with locals := [(1,scalar (readWord env.input 0))]}⟩) = _
      rw [input]
    mirStep (entered env journal (rootActivation journal n depth)).mir
    · intro budget _
      simp [MIR.State.transition, entry, functions, MIR.State.function, MIR.State.required,
        MIR.State.readValue, MIR.State.Value.fits, MIR.State.callSignature, MIR.State.ValueType.same,
        MIR.State.start, MIR.State.typedWords, MIR.State.next, MIR.State.advance, frame, scalar, mirCfg,
        entered, rootActivation, Activation.continuation, List.mapM, List.mapM.loop,
        Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl
    exact .done _
  · simpa [RootEnter.initialFrame,physical,startCut,entered,rootActivation,frame,memory0,input,helperPC] using
      RootEnter.group0 env journal (fun _ => 0) 0 0

def outputMemory (value : Word) : List Byte := RootFinish.memory1 (fun _ => value) 0

@[simp] private theorem outputLength (value : Word) : (outputMemory value).length = 32 :=
  RootFinish.length1 _ _

private theorem expandOutput (value : Word) : expand (outputMemory value) 0 32 = .ok (outputMemory value) := by
  simpa [pad] using (expand_at (outputMemory value) 32 0 32
    (by simp [requiredWords,memoryWords]) (by decide))

def outputBytes (value : Word) : List Byte := readBytes (outputMemory value) 0 32

private theorem outputWord (value : Word) : outputBytes value = wordBytes value := by
  unfold outputBytes outputMemory RootFinish.memory1 put
  simpa only [wordBytes_length] using
    readBytes_writeBytes_same (pad (memory0 (fun _ => value) 0) 32) (wordBytes value) 0
      (by simp [pad,wordBytes_length])

def evmReturn (env : World.Environment) (value : Word) : Frame :=
  {physical env haltPC [0,32] with memory := outputMemory value}

private theorem evmHalt (env : World.Environment) (journal : Journal) (value : Word) (gas : Nat) :
    instruction cfg journal {evmReturn env value with gas} =
      .ok (.done ⟨.success,outputBytes value,journal,gas,0⟩) := by
  have schema : available cfg 0xf3 = ⟨true,0,0,2,0⟩ := by decide +kernel
  have decoded := code.instruction_eq cfg journal {evmReturn env value with gas}
  change instruction cfg journal {evmReturn env value with gas} =
    instructionWithImage cfg journal {evmReturn env value with gas} code.size 0xf3
      (code.immediate haltPC) (fun target => (code.jumps 0).contains target.toNat) at decoded
  rw [decoded]
  simp [evmReturn,physical,haltPC,instructionWithImage,imageSize,schema,fork,pureOp,withMemory,
    memoryCharge,memoryWords,requiredWords,expandOutput,Bind.bind,Except.bind,outputBytes] <;> rfl

def stored (journal : Journal) (n : Nat) (depth : n+1 < 128) : MIR.State.Machine :=
  let a := rootActivation journal n depth
  ⟨{a.cursor with next := 3},[],
    {frame journal [] with
      memory := outputMemory (result n),
      locals := MIR.State.put a.callerFrame.locals a.slot (scalar (result n))}⟩

private theorem mirTail (env : World.Environment) (journal : Journal) (n : Nat)
    (depth : n+1 < 128) (work : Nat) :
    MIR.State.run (work+2) (mirCfg env) functions
      (returned env journal (rootActivation journal n depth)).mir =
      .ok (MIR.State.finish (.success (outputBytes (result n))) (stored journal n depth).frame) := by
  have store : MIR.State.transition (work+1) (mirCfg env) functions
        (returned env journal (rootActivation journal n depth)).mir =
        .ok (.next 0 (stored journal n depth)) := by
    simp [MIR.State.transition, entry, functions, MIR.State.function, MIR.State.required,
      MIR.State.instruction, MIR.State.operation, MIR.State.memoryOperation, MIR.State.assign,
      MIR.State.effect, MIR.State.next, MIR.State.advance, MIR.State.read, MIR.State.readValue,
      MIR.State.Value.fits, MIR.State.Value.word, MIR.State.put, scalar, mirCfg, returned, rootActivation,
      frame, List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure,
      wordBytes_length, expand, requiredWords, memoryWords, memoryLimit,
      outputMemory, RootFinish.memory1, memory0, put, pad, stored] <;> rfl
  have halt : MIR.State.transition work (mirCfg env) functions (stored journal n depth) =
        .ok (.finished (MIR.State.finish (.success (outputBytes (result n)))
          (stored journal n depth).frame)) := by
    change (expand (outputMemory (result n)) 0 32).map (fun memory => MIR.State.Transition.finished
      (MIR.State.finish (.success (readBytes memory 0 32))
        {(stored journal n depth).frame with memory})) = _
    rw [expandOutput]
    rfl
  rw [show work+2 = (work+1)+1 by omega, MIR.State.run_next _ store]
  simp only [Nat.not_lt_zero, ite_false, Nat.sub_zero]
  exact MIR.State.run_finished _ halt

theorem entryAgreement (env : World.Environment) (journal : Journal) (n : Nat)
    (depth : n+1 < 128) (input : readWord env.input 0 = word n) (mirWork evmWork gas : Nat) :
    BackendEntry.observeMir (MIR.State.execute (mirWork + (10 + 8*n)) (mirCfg env)
      functions entry (frame journal [])) = some ⟨.success,wordBytes (result n),finalize journal⟩ ∧
    (execute (evmWork + (20 + 17*n)) cfg journal {physical env 0 [] with gas}).map
      (fun result => {result with work := 0}) =
      if gas < 69 + 62*n then .ok ⟨.outOfGas,[],journal,0,0⟩
      else .ok ⟨.success,wordBytes (result n),finalize journal,gas-(69 + 62*n),0⟩ := by
  rw [← outputWord (result n)]
  let a := rootActivation journal n depth
  have joined := (rootEntry env journal n depth input).append (nested env journal a)
  constructor
  · have path : MIR.State.Prefix (mirCfg env) functions (startCut env journal).mir
        (returned env journal a).mir (3 + (5 + 8*n)) := joined.mir
    have work : mirWork + (10 + 8*n) = (mirWork+2) + (3 + (5 + 8*n)) := by omega
    rw [work, path.resumeExecute (by change 128 ≠ 0; decide) rfl, mirTail env journal n depth]
    rfl
  · have finish : MeteredPrefix cfg journal (returned env journal a).physical
        journal (evmReturn env (result n)) 5 14 := by
      simpa [RootFinish.initialFrame,physical,returned,a,rootActivation,memory0,evmReturn,outputMemory,haltPC] using
        RootFinish.group0 env journal (fun _ => result n) 0 0
    have paid : MeteredPrefix cfg journal (physical env 0 []) journal
        (evmReturn env (result n)) (19+17*n) (69+62*n) := by
      have path := joined.physical.append finish
      change MeteredPrefix cfg journal (physical env 0 []) journal (evmReturn env (result n))
        ((5+(9+17*n))+5) ((19+(36+62*n))+14) at path
      rw [show 5+(9+17*n)+5 = 19+17*n by omega,
        show 19+(36+62*n)+14 = 69+62*n by omega] at path
      exact path
    by_cases short : gas < 69 + 62*n
    · have work : evmWork + (20 + 17*n) = (evmWork+1) + (19+17*n) := by omega
      obtain ⟨spent,_,failed⟩ := paid.rollbackOutOfGas (evmWork+1) gas short
      rw [work, failed]
      simp only [short, ite_true]
      rfl
    · have work : evmWork + (20 + 17*n) = evmWork+1+(19+17*n) := by omega
      rw [work]
      simp only [short, ite_false]
      unfold execute
      rw [paid.paid_halt (fun g => ⟨.success,outputBytes (result n),journal,g,0⟩)
        (evmHalt env journal (result n)) evmWork gas (by omega)]
      rfl

#print axioms sourceFunctions_bound
#print axioms nested
#print axioms entryAgreement

end ChangingRecursion
