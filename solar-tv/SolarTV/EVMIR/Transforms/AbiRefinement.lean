import SolarTV.EVMIR.Transforms.SuccessBudget
import SolarTV.EVMIR.State.SlotCarry

/-! Discover modeled root routes starting from the emitted runtime. At
messages the call policy validates the actual target, operands, code and
memory. The search takes ABI bytes and a journal, rather than plans or
intermediate snapshots. -/

namespace SolarTV.EVM.AbiRefinement
open EvmRules SolarTV.Execution State FlashEntry RootRefinement MIR.CallHandoff

structure Image where
  cfg : Config
  code : CodeChunks
  cancun : cfg.fork = .cancun
  known : cfg.unknownCode = none

def Image.entry (image : Image) (environment : World.Environment) (probe : Nat) : Frame :=
  ⟨environment,image.code.bytes,0,[],[],[],probe⟩

theorem expanded {memory : List Byte} {offset count : Nat}
    (same : (expand memory offset count).toOption = some memory) :
    expand memory offset count = .ok memory := by
  cases growth : expand memory offset count <;> simp_all [Except.toOption]

private theorem fetched {image : Image} {frame : Frame} {pc : Nat} {byte : Byte}
    (boundImage : frame.code = image.code.bytes) (found : image.code.get? pc = some byte) :
    frame.code[pc]? = some byte := by
  rw [boundImage, ← CodeChunks.get_eq]
  exact found

private def recovery (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) :
    Option (PermitRecovery.Site image.cfg world frame) :=
  match shape : frame.stack with
  | target :: off :: len :: out :: size :: tail => do
    if checks : target = 1 ∧ available image.cfg 0x5a = ⟨true,2,0,0,1⟩ ∧
        available image.cfg 0xfa = ⟨true,2600,0,6,1⟩ ∧
        image.code.get? frame.pc = some 0x5a ∧ image.code.get? (frame.pc+1) = some 0xfa ∧
        tail.length+5 < 1024 ∧ frame.environment.depth < 1024 ∧ (account world 1).code = [] ∧
        (expand frame.memory off.toNat len.toNat).toOption = some frame.memory ∧
        (expand frame.memory out.toNat size.toNat).toOption = some frame.memory then
      have ⟨targetOne,gasSchema,callSchema,gasOp,callOp,room,depth,empty,input,output⟩ := checks
      return ⟨off,len,out,size,tail,image.cancun,image.known,gasSchema,callSchema,
        fetched boundImage gasOp,fetched boundImage callOp,by simpa only [targetOne] using shape,room,depth,empty,expanded input,expanded output⟩
    else none
  | _ => none

private def store (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) : Option (PermitRecovery.Store image.cfg world frame image.code) :=
  match shape : frame.stack with
  | slot :: value :: tail =>
    if checks : image.code.get? frame.pc = some 0x55 ∧
        available image.cfg 0x55 = ⟨true,5000,0,2,0⟩ ∧
        frame.environment.isStatic = false ∧ frame.pc < image.code.size ∧ tail.length ≤ 1024 then
      some ⟨slot,value,tail,boundImage,checks.1,image.cancun,checks.2.1,checks.2.2.1,
        checks.2.2.2.1,shape,checks.2.2.2.2⟩
    else none
  | _ => none

/-- The token returns the first calldata bit. This admits a real successful
transfer and a false transferFrom under one exact child-code policy. -/
private def selectorToken : CodeChunks :=
  .leaf ⟨[0x5f,0x35,0x60,0xff,0x1c,0x5f,0x52,0x60,32,0x5f,0xf3],11,rfl,9,[],by decide +kernel⟩

private def returnTrueToken : CodeChunks :=
  .leaf ⟨CallRefinement.returnTrueCode,8,rfl,6,[],by decide +kernel⟩

private def tokenImage (bytes : List Byte) : Option {code : CodeChunks // bytes = code.bytes} :=
  if selected : bytes = selectorToken.bytes then some ⟨selectorToken,selected⟩
  else if selected : bytes = returnTrueToken.bytes then some ⟨returnTrueToken,selected⟩
  else none

private def tokenReply (image : Image) (world : Journal) (frame : Frame) (request : Request)
    (code : CodeChunks) (codeEq : (destination request world).bytes = code.bytes)
    (depth : frame.environment.depth < 1024)
    (ordinary : precompile image.cfg.fork (request.destination.setWidth 160) = false) :
    Option (FlashRepayment.Child image.cfg world frame request) := do
  let probe := 64
  let entry := FlashRepayment.Child.start world frame request probe
  let trace ← MeteredSample.scan image.cfg code image.cancun (· == 0xf3) code.used
    (entered request world) entry codeEq
  let last := trace.last
  match stack : last.stack with
  | offset :: size :: tail =>
    if checked : code.get? last.pc = some 0xf3 ∧
        available image.cfg 0xf3 = ⟨true,0,0,2,0⟩ ∧ tail.length ≤ 1024 ∧ trace.debit < 64 ∧
        (expand last.memory offset.toNat size.toNat).toOption = some last.memory then
      have opcode : last.code[last.pc]? = some 0xf3 := by
        rw [trace.image]
        change (destination request world).bytes[last.pc]? = some 0xf3
        rw [codeEq, ← CodeChunks.get_eq]
        exact checked.1
      return FlashRepayment.Child.ofPath image.known depth ordinary probe trace.checked
        checked.2.2.2.1 (readBytes last.memory offset.toNat size.toNat)
        (outputReady image.cfg trace.journal last offset size tail false opcode checked.2.1 stack
          checked.2.2.1 (expanded checked.2.2.2.2))
    else none
  | _ => none

private def pricedToken (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (asset : Address) :
    Option (FlashRepayment.PolicySite image.cfg world frame) :=
  match stack : frame.stack with
  | target :: value :: off :: len :: out :: size :: tail =>
    let request : Request := ⟨0,target,off,len⟩
    if checked : value = 0 ∧ out = 0 ∧ size = 0 ∧ target.setWidth 160 = asset ∧
        available image.cfg 0x5a = ⟨true,2,0,0,1⟩ ∧ available image.cfg 0xf1 = ⟨true,2600,0,7,1⟩ ∧
        available image.cfg 0x3d = ⟨true,2,0,0,1⟩ ∧
        image.code.get? frame.pc = some 0x5a ∧ image.code.get? (frame.pc+1) = some 0xf1 ∧
        image.code.get? (frame.pc+2) = some 0x3d ∧ tail.length+6 < 1024 ∧
        frame.environment.depth < 1024 ∧ (expand frame.memory off.toNat len.toNat).toOption = some frame.memory ∧
        (expand frame.memory 0 0).toOption = some frame.memory ∧
        precompile image.cfg.fork (target.setWidth 160) = false then do
      have ⟨value,out,size,_target,gasSchema,callSchema,sizeSchema,gasOp,callOp,sizeOp,room,depth,
        input,output,ordinary⟩ := checked
      let ⟨code,codeEq⟩ ← tokenImage (destination request world).bytes
      let child ← tokenReply image world frame request code codeEq depth ordinary
      return {
        request, tail, fork := image.cancun, known := image.known, gasSchema, callSchema, sizeSchema,
        gasOp := fetched boundImage gasOp, callOp := fetched boundImage callOp,
        sizeOp := fetched boundImage sizeOp,
        shape := by simpa [request, Request.args, value, out, size] using stack,
        room, depth, input := expanded input, output := expanded output, child}
    else none
  | _ => none

private structure BorrowerSite (image : Image) (world : Journal) (frame : Frame) where
  request : Request
  resumed : Frame
  sameCode : resumed.code = frame.code
  original : SlotCarry.replace frame 0 request.gas = frame
  segment : ∀ sample gas, gas < 2^256 →
    Segment image.cfg world (SlotCarry.replace frame 0 sample) (entered request world)
      resumed gas 2 (charge image.cfg request world)

private def borrower (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (caller : Address) :
    Option (BorrowerSite image world frame) :=
  match stack : frame.stack with
  | requestGas :: target :: value :: off :: len :: out :: size :: tail =>
    let request : Request := ⟨requestGas,target,off,len⟩
    if checked : value = 0 ∧ out = 0 ∧ size = 0 ∧ target.setWidth 160 = caller ∧
        available image.cfg 0xf1 = ⟨true,2600,0,7,1⟩ ∧ available image.cfg 0 = ⟨true,0,0,0,0⟩ ∧
        image.code.get? frame.pc = some 0xf1 ∧ tail.length ≤ 1017 ∧ frame.environment.depth < 1024 ∧
        (expand frame.memory off.toNat len.toNat).toOption = some frame.memory ∧ (expand frame.memory 0 0).toOption = some frame.memory ∧
        (destination request world).bytes = [0] ∧ precompile image.cfg.fork (target.setWidth 160) = false then
      have ⟨value,out,size,_target,schema,stop,opcode,room,depth,input,output,child,ordinary⟩ := checked
      have shape : frame.stack = request.gas :: (request.args ++ tail) := by
        simpa [request, Request.args, value, out, size] using stack
      some {
        request
        resumed := {frame with pc := frame.pc+1, stack := 1 :: tail, returnData := []}
        sameCode := rfl
        original := by cases frame; simp_all [SlotCarry.replace, request]
        segment := fun sample gas word => by
          have carried : (SlotCarry.replace frame 0 sample).stack = sample :: (request.args ++ tail) := by
            simp only [SlotCarry.replace, shape, List.set_cons_zero]
          exact Segment.borrower image.cfg world (SlotCarry.replace frame 0 sample)
            {request with gas := sample} tail gas word image.cancun image.known
            schema stop (fetched boundImage opcode) carried room depth (expanded input) (expanded output)
            child ordinary
      }
    else none
  | _ => none

private structure RevertingSite (image : Image) (world : Journal) (frame : Frame) where
  request : Request
  resumed : Frame
  sameCode : resumed.code = frame.code
  original : SlotCarry.replace frame 0 request.gas = frame
  segment : ∀ sample gas, gas ≤ sample.toNat →
    Segment image.cfg world (SlotCarry.replace frame 0 sample) (entered request world)
      resumed gas 4 (charge image.cfg request world+4)

private def revertingBorrower (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (caller : Address) :
    Option (RevertingSite image world frame) :=
  match stack : frame.stack with
  | requestGas :: target :: value :: off :: len :: out :: size :: tail =>
    let request : Request := ⟨requestGas,target,off,len⟩
    if checked : value = 0 ∧ out = 0 ∧ size = 0 ∧ target.setWidth 160 = caller ∧
        available image.cfg 0xf1 = ⟨true,2600,0,7,1⟩ ∧
        available image.cfg 0x5f = ⟨true,2,0,0,1⟩ ∧
        available image.cfg 0xfd = ⟨true,0,0,2,0⟩ ∧ available image.cfg 0x15 = ⟨true,3,0,1,1⟩ ∧
        image.code.get? frame.pc = some 0xf1 ∧ image.code.get? (frame.pc+1) = some 0x15 ∧
        tail.length ≤ 1017 ∧ frame.environment.depth < 1024 ∧
        (expand frame.memory off.toNat len.toNat).toOption = some frame.memory ∧
        (expand frame.memory 0 0).toOption = some frame.memory ∧
        (destination request world).bytes = CallRefinement.emptyRevertCode ∧
        precompile image.cfg.fork (target.setWidth 160) = false then
      have ⟨value,out,size,_target,schema,zero,revertOp,test,opcode,nextOp,room,depth,
        input,output,child,ordinary⟩ := checked
      have shape : frame.stack = request.gas :: (request.args ++ tail) := by
        simpa [request, Request.args, value, out, size] using stack
      some {
        request
        resumed := {frame with pc := frame.pc+1, stack := 0 :: tail, returnData := []}
        sameCode := rfl
        original := by cases frame; simp_all [SlotCarry.replace, request]
        segment := fun sample gas covers => by
          have carried : (SlotCarry.replace frame 0 sample).stack = sample :: (request.args ++ tail) := by
            simp only [SlotCarry.replace, shape, List.set_cons_zero]
          exact Segment.revertingBorrower image.cfg world (SlotCarry.replace frame 0 sample)
            {request with gas := sample} tail gas covers image.cancun image.known schema zero revertOp
            test (fetched boundImage opcode) (fetched boundImage nextOp) carried room depth
            (expanded input) (expanded output) child ordinary
      }
    else none
  | _ => none

inductive Event where
  | recover | store | token (asset : Address) | sample | borrower (caller : Address)

/-- The opened frame can follow either guard exit before the next
scheduled event. All other cuts must match the remaining call policy. -/
private def stops (opcode : Byte) : Bool :=
  [0,0xf3,0xfd,0xfe].contains opcode

private def boundary (opcode : Byte) : Bool :=
  stops opcode || [0x5a,0x55,0xf1].contains opcode

private def terminal (image : Image) (world : Journal) (frame : Frame) (gas : Nat)
    (boundImage : frame.code = image.code.bytes) (byte : Byte)
    (opcode : image.code.get? frame.pc = some byte) : Option (Closed image.cfg world frame gas) :=
  let action := instructionWithImage image.cfg world {frame with gas} image.code.size byte
    (image.code.immediate frame.pc) (fun target => (image.code.jumps 0).contains target.toNat)
  match executed : action with
  | .ok (.done result) =>
    some (.halt result (ERC20Layout.opcodeAt image.cfg world image.code frame gas byte _ boundImage opcode executed))
  | _ => none

def follow (image : Image) (probe scanFuel : Nat) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (gas : Nat) (word : gas < 2^256)
    (events : List Event) : Option (Closed image.cfg world frame gas) := do
  let path ← MeteredSample.scan image.cfg image.code image.cancun boundary
    scanFuel world {frame with gas := probe} boundImage
  let live := path.last
  let current := path.journal
  let liveImage : live.code = image.code.bytes := path.image.trans boundImage
  let trace : Segment image.cfg world frame current live gas path.work path.debit :=
    ⟨(Segment.metered path.checked).paid, (Segment.metered path.checked).unpaid⟩
  if short : gas < path.debit then
    return .exhausted path.work (trace.unpaid short)
  else
    let balance := gas-path.debit
    have balanceWord : balance < 2^256 := by dsimp [balance]; omega
    let next := (match opcode : image.code.get? live.pc with
    | none => none
    | some byte =>
      if stops byte then terminal image current live balance liveImage byte opcode
      else
        match events with
        | .recover :: more => do
          let site ← recovery image current live liveImage
          if short : balance < 2+site.fee+3047 then
            let failure ← MeteredSample.scan image.cfg image.code image.cancun stops scanFuel
              (warmAddress current 1) site.failed liveImage
            if debit : 47 < failure.debit then
              return .recoveryShort site failure debit balanceWord short
            else none
          else
            let tail ← follow image probe scanFuel (warmAddress current 1) site.returned liveImage
              (balance-(2+site.fee+3000)) (by omega) more
            return .recoveryPaid site balanceWord (by omega) tail
        | .store :: more => do
          let checked ← store image current live liveImage
          Closed.resume (checked.segment balance) fun _ =>
            follow image probe scanFuel checked.journalAfter checked.frameAfter liveImage
              (balance-checked.debit balance) (by omega) more
        | .token asset :: more => do
          let site ← pricedToken image current live liveImage asset
          Closed.resume (Segment.pricedToken site balanceWord) fun _ =>
            follow image probe scanFuel site.child.journal site.returned liveImage
              (balance-site.debit) (by omega) more
        | .sample :: more =>
          if checked : byte = 0x5a ∧ available image.cfg 0x5a = ⟨true,2,0,0,1⟩ ∧ live.stack.length < 1024 then
            let sampled : Frame := {(MessageBoundary.afterGas {live with gas := balance}) with gas := probe}
            Closed.resume (Segment.sample image.cfg current live balance probe
              (fetched liveImage (checked.1 ▸ opcode)) checked.2.1 checked.2.2) fun _ =>
                follow image probe scanFuel current sampled liveImage (balance-2) (by omega) more
          else none
        | .borrower caller :: more => do
          if let some site := revertingBorrower image current live liveImage caller then
            if covers : balance ≤ site.request.gas.toNat then
              return ← Closed.resume (site.original ▸ site.segment site.request.gas balance covers) fun _ =>
                follow image probe scanFuel (entered site.request current) site.resumed
                  (site.sameCode.trans liveImage) (balance-(charge image.cfg site.request current+4)) (by omega) more
          let site ← borrower image current live liveImage caller
          Closed.resume (site.original ▸ site.segment site.request.gas balance balanceWord) fun _ =>
            follow image probe scanFuel (entered site.request current) site.resumed
              (site.sameCode.trans liveImage) (balance-charge image.cfg site.request current) (by omega) more
        | [] => none : Option (Closed image.cfg current live balance))
    let tail ← next
    return .prepend trace tail
termination_by structural events

inductive Entry where
  | permit | flashLoan

def Entry.events (entry : Entry) (environment : World.Environment) : List Event :=
  match entry with
  | .permit => [.recover,.store,.store]
  | .flashLoan =>
    let asset := (readWord environment.input 4).setWidth 160
    [.token asset,.sample,.borrower environment.caller,.token asset]

structure Pair (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (gas probe : Nat) where
  old : Closed before.cfg oldWorld (before.entry environment probe) gas
  new : Closed after.cfg newWorld (after.entry environment probe) gas
  related : equivalent before.cfg after.cfg .refine
    (.ok (BudgetedPath.settle oldWorld old.result)) (.ok (BudgetedPath.settle newWorld new.result))

def check (entry : Entry) (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (gas probe scanFuel : Nat) :
    Option (Pair before after environment oldWorld newWorld gas probe) := do
  if word : gas < 2^256 then
    let old ← follow before probe scanFuel oldWorld (before.entry environment probe) rfl gas word
      (entry.events environment)
    let new ← follow after probe scanFuel newWorld (after.entry environment probe) rfl gas word
      (entry.events environment)
    if related : equivalent before.cfg after.cfg .refine
      (.ok (BudgetedPath.settle oldWorld old.result)) (.ok (BudgetedPath.settle newWorld new.result)) then
      return ⟨old,new,related⟩
    else none
  else none

theorem Pair.refinement {before after environment oldWorld newWorld gas probe}
    (pair : Pair before after environment oldWorld newWorld gas probe) (oldFuel newFuel : Nat) :
    equivalent before.cfg after.cfg .refine
      (State.execute (oldFuel+pair.old.work) before.cfg oldWorld (before.entry environment gas))
      (State.execute (newFuel+pair.new.work) after.cfg newWorld (after.entry environment gas)) :=
  RootRefinement.refines pair.old pair.new pair.related oldFuel newFuel

private def fundedTerminal (stop : Stop) (image : Image) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (events : List Event) :
    Option (Σ data, SuccessBudget.Exit image.cfg world frame stop data) :=
  match stop with
  | .success =>
    if checked : image.code.get? frame.pc = some 0 ∧ events.isEmpty = true ∧
        available image.cfg 0 = ⟨true,0,0,0,0⟩ ∧ frame.stack.length ≤ 1024 then
      some ⟨[],⟨world,frame,0,0,0,0,SuccessBudget.Path.metered (.done _ _),
        FlashRepayment.stop image.cfg world frame (fetched boundImage checked.1)
          checked.2.2.1 checked.2.2.2⟩⟩
    else none
  | .reverted =>
    match stack : frame.stack with
    | offset :: size :: tail =>
      if checked : image.code.get? frame.pc = some 0xfd ∧
          available image.cfg 0xfd = ⟨true,0,0,2,0⟩ ∧ tail.length ≤ 1024 ∧
          (expand frame.memory offset.toNat size.toNat).toOption = some frame.memory then
        some ⟨readBytes frame.memory offset.toNat size.toNat,
          ⟨world,frame,0,0,0,0,SuccessBudget.Path.metered (.done _ _),
            revertReady image.cfg world frame offset size tail (fetched boundImage checked.1)
              checked.2.1 stack checked.2.2.1 (expanded checked.2.2.2)⟩⟩
      else none
    | _ => none
  | _ => none

private theorem revertIgnoresSample (cfg : Config) (world : Journal) (frame : Frame)
    (offset size : Word) (tail : Stack) (slot : Nat)
    (opcode : frame.code[frame.pc]? = some 0xfd) (schema : available cfg 0xfd = ⟨true,0,0,2,0⟩)
    (stack : frame.stack = offset :: size :: tail) (room : tail.length ≤ 1024)
    (memory : expand frame.memory offset.toNat size.toNat = .ok frame.memory) (past : 2 ≤ slot)
    (word : Word) (fuel gas : Nat) :
    State.run fuel cfg world {SlotCarry.replace frame slot word with gas} =
      State.run fuel cfg world {frame with gas} := by
  obtain ⟨slot, rfl⟩ := Nat.exists_eq_add_of_le past
  have operands : (SlotCarry.replace frame (2+slot) word).stack = offset :: size :: tail.set slot word := by
    simp [SlotCarry.replace, stack, Nat.add_comm 2 slot]
  cases fuel with
  | zero => rw [State.run, State.run]
  | succ fuel =>
    rw [run_done fuel (revertReady cfg world (SlotCarry.replace frame (2+slot) word)
        offset size _ opcode schema operands (by simpa using room) memory gas),
      run_done fuel (revertReady cfg world frame offset size tail opcode schema stack room memory gas)]
    rfl

private def carriedRevert (image : Image) (world : Journal) (frame : Frame) (probe : Nat)
    (route : SlotCarry.Prefix image.cfg world
      {frame with pc := frame.pc+1, stack := 0 :: frame.stack, gas := probe} 0)
    (boundImage : route.last.code = image.code.bytes)
    (sample : frame.code[frame.pc]? = some 0x5a)
    (gasSchema : available image.cfg 0x5a = ⟨true,2,0,0,1⟩) (stackRoom : frame.stack.length < 1024) :
    Option (Σ data, SuccessBudget.Exit image.cfg world frame .reverted data) :=
  match stack : route.last.stack with
  | offset :: size :: tail =>
    if checked : image.code.get? route.last.pc = some 0xfd ∧
        available image.cfg 0xfd = ⟨true,0,0,2,0⟩ ∧ tail.length ≤ 1024 ∧
        (expand route.last.memory offset.toNat size.toNat).toOption = some route.last.memory ∧
        2 ≤ route.lastSlot then
      let op := fetched boundImage checked.1
      let schema := checked.2.1
      let room := checked.2.2.1
      let memory := expanded checked.2.2.2.1
      let past := checked.2.2.2.2
      some ⟨readBytes route.last.memory offset.toNat size.toNat,
        ⟨route.journal,route.last,route.work+1,0,2+route.debit,2+route.debit,
          SuccessBudget.Path.afterSample probe sample gasSchema stackRoom fun word => by
            let carried := SuccessBudget.Path.metered (route.checked word)
            refine ⟨⟨Nat.le_refl _,?_⟩,carried.short⟩
            intro fuel gas paid wordGas
            let first : Frame := {frame with pc := frame.pc+1, stack := 0 :: frame.stack, gas := probe}
            change State.run (fuel+route.work) image.cfg world {SlotCarry.replace first 0 word with gas} = _
            rw [carried.funded.run fuel gas paid wordGas,
              revertIgnoresSample _ _ _ offset size tail _ op schema stack room memory past word],
          revertReady image.cfg route.journal route.last offset size tail op schema stack room memory⟩⟩
    else none
  | _ => none

/-- Discover a funded route once. The exact admission and debit then
certify that route at every starting budget. -/
private def fundedExit (stop : Stop) (image : Image) (probe scanFuel : Nat) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (events : List Event) :
    Option (Σ data, SuccessBudget.Exit image.cfg world frame stop data) := do
  let found ← MeteredSample.scan image.cfg image.code image.cancun boundary
    scanFuel world {frame with gas := probe} boundImage
  let live := found.last
  let current := found.journal
  let liveImage : live.code = image.code.bytes := found.image.trans boundImage
  let path := SuccessBudget.Path.metered found.checked
  let trace : SuccessBudget.Path image.cfg world frame current live found.work 0 found.debit found.debit :=
    ⟨⟨path.funded.affordable,path.funded.run⟩,path.short⟩
  let next := (if let some found := fundedTerminal stop image current live liveImage events then
    some found
  else
    match events with
    | .recover :: more => do
      let site ← recovery image current live liveImage
      let failure ← MeteredSample.scan image.cfg image.code image.cancun stops scanFuel
        (warmAddress current 1) site.failed liveImage
      if debit : 47 < failure.debit then
        let ⟨data,tail⟩ ← fundedExit stop image probe scanFuel (warmAddress current 1) site.returned liveImage more
        return ⟨data,tail.prepend (SuccessBudget.Path.recover site failure debit)⟩
      else none
    | .store :: more => do
      let site ← store image current live liveImage
      let ⟨data,tail⟩ ← fundedExit stop image probe scanFuel site.journalAfter site.frameAfter liveImage more
      return ⟨data,tail.prepend (SuccessBudget.Path.store site)⟩
    | .token asset :: more => do
      let site ← pricedToken image current live liveImage asset
      let ⟨data,tail⟩ ← fundedExit stop image probe scanFuel site.child.journal site.returned liveImage more
      return ⟨data,tail.prepend (SuccessBudget.Path.exactDebit fun gas word =>
        Segment.pricedToken site (gas := gas) word)⟩
    | .sample :: .borrower caller :: more => do
      if checked : image.code.get? live.pc = some 0x5a ∧
          available image.cfg 0x5a = ⟨true,2,0,0,1⟩ ∧ live.stack.length < 1024 then
        let sampled := {live with pc := live.pc+1, stack := 0 :: live.stack, gas := probe}
        let route ← SlotCarry.scan image.cfg image.code image.cancun boundary scanFuel current sampled 0 liveImage
        let callImage : route.last.code = image.code.bytes := route.image.trans liveImage
        if reverting : stop = .reverted then
          if let some found := carriedRevert image current live probe route callImage
              (fetched liveImage checked.1) checked.2.1 checked.2.2 then
            return reverting.symm ▸ found
        if top : route.lastSlot = 0 then
          if let some site := revertingBorrower image route.journal route.last callImage caller then
            let ⟨data,tail⟩ ← fundedExit stop image probe scanFuel (entered site.request route.journal)
              site.resumed (site.sameCode.trans callImage) more
            let debit := 2 + (route.debit + (charge image.cfg site.request route.journal+4))
            return ⟨data,tail.prepend (SuccessBudget.Path.exactDebit
              (work := (4+route.work)+1) (debit := debit) fun gas word => by
              let sample := BitVec.ofNat 256 (gas-2)
              have carriesGas : gas-2-route.debit ≤ sample.toNat := by
                simp [sample, Nat.mod_eq_of_lt (by omega : gas-2 < 2^256)]
              have carried := route.checked sample
              rw [top] at carried
              let head := Segment.sample image.cfg current live gas probe
                (fetched liveImage checked.1) checked.2.1 checked.2.2
              have continued := (Segment.metered (gas := gas-2) carried).append
                (site.segment sample (gas-2-route.debit) carriesGas)
              have sampledFrame : SlotCarry.replace sampled 0 sample =
                  {MessageBoundary.afterGas {live with gas} with gas := probe} := by
                simp [sampled, SlotCarry.replace, sample, MessageBoundary.afterGas]
              exact head.append (sampledFrame ▸ continued))⟩
          let site ← borrower image route.journal route.last callImage caller
          let ⟨data,tail⟩ ← fundedExit stop image probe scanFuel (entered site.request route.journal)
            site.resumed (site.sameCode.trans callImage) more
          let debit := route.debit + charge image.cfg site.request route.journal
          return ⟨data,tail.prepend (SuccessBudget.Path.afterSample (work := route.work+2)
            (spare := 0) (minimum := debit) (debit := debit) probe
            (fetched liveImage checked.1) checked.2.1 checked.2.2 fun sample => by
              have carried := route.checked sample
              rw [top] at carried
              exact (SuccessBudget.Path.metered carried).appendExact
                (SuccessBudget.Path.exactDebit (site.segment sample)))⟩
        else none
      else none
    | _ => none : Option (Σ data, SuccessBudget.Exit image.cfg current live stop data))
  let ⟨data,tail⟩ ← next
  return ⟨data,tail.prepend trace⟩
termination_by structural events

private def successExit (image : Image) (probe scanFuel : Nat) (world : Journal) (frame : Frame)
    (boundImage : frame.code = image.code.bytes) (events : List Event) :
    Option (SuccessBudget.Exit image.cfg world frame) := do
  let ⟨data,exit⟩ ← fundedExit .success image probe scanFuel world frame boundImage events
  if empty : data = [] then some (empty ▸ exit) else none

structure SuccessfulPair (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (probe : Nat) where
  old : SuccessBudget.Exit before.cfg oldWorld (before.entry environment probe)
  new : SuccessBudget.Exit after.cfg newWorld (after.entry environment probe)
  earlier : new.minimum ≤ old.minimum
  cheaper : new.debit ≤ old.debit
  same : observe before.cfg .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
    observe after.cfg .exact ⟨.success,[],finalize new.lastWorld,0,0⟩

def checkSuccess (entry : Entry) (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (probe scanFuel : Nat) :
    Option (SuccessfulPair before after environment oldWorld newWorld probe) := do
  let events := entry.events environment
  let old ← successExit before probe scanFuel oldWorld (before.entry environment probe) rfl events
  let new ← successExit after probe scanFuel newWorld (after.entry environment probe) rfl events
  if checked : new.minimum ≤ old.minimum ∧ new.debit ≤ old.debit ∧
      observe before.cfg .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
        observe after.cfg .exact ⟨.success,[],finalize new.lastWorld,0,0⟩ then
    return ⟨old,new,checked.1,checked.2.1,checked.2.2⟩
  else none

abbrev checkPermitSuccess := checkSuccess .permit

theorem SuccessfulPair.refinement {before after environment oldWorld newWorld probe}
    (pair : SuccessfulPair before after environment oldWorld newWorld probe) (fuel₁ fuel₂ gas : Nat)
    (word : gas < 2^256) :
    equivalent before.cfg after.cfg .refine
      (State.execute (fuel₁+(1+pair.old.work+pair.old.spare)) before.cfg oldWorld
        (before.entry environment gas))
      (State.execute (fuel₂+(1+pair.new.work+pair.new.spare)) after.cfg newWorld
        (after.entry environment gas)) :=
  pair.old.refines pair.new pair.earlier pair.cheaper pair.same fuel₁ fuel₂ gas word

/-- A priced reverting path can consume only a prefix of the call policy.
Both images must publish the same bytes and restore equivalent checkpoints. -/
structure RevertedPair (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (probe : Nat) where
  data : List Byte
  old : SuccessBudget.Exit before.cfg oldWorld (before.entry environment probe) .reverted data
  new : SuccessBudget.Exit after.cfg newWorld (after.entry environment probe) .reverted data
  earlier : new.minimum ≤ old.minimum
  cheaper : new.debit ≤ old.debit
  same : observe before.cfg .exact ⟨.reverted,data,oldWorld,0,0⟩ =
    observe after.cfg .exact ⟨.reverted,data,newWorld,0,0⟩

def checkRevert (entry : Entry) (before after : Image) (environment : World.Environment)
    (oldWorld newWorld : Journal) (probe scanFuel : Nat) :
    Option (RevertedPair before after environment oldWorld newWorld probe) := do
  let events := entry.events environment
  let ⟨data,old⟩ ← fundedExit .reverted before probe scanFuel oldWorld
    (before.entry environment probe) rfl events
  let ⟨reply,new⟩ ← fundedExit .reverted after probe scanFuel newWorld
    (after.entry environment probe) rfl events
  if sameData : reply = data then
    let new := sameData ▸ new
    if checked : new.minimum ≤ old.minimum ∧ new.debit ≤ old.debit ∧
        observe before.cfg .exact ⟨.reverted,data,oldWorld,0,0⟩ =
          observe after.cfg .exact ⟨.reverted,data,newWorld,0,0⟩ then
      some ⟨data,old,new,checked.1,checked.2.1,checked.2.2⟩
    else none
  else none

theorem RevertedPair.refinement {before after environment oldWorld newWorld probe}
    (pair : RevertedPair before after environment oldWorld newWorld probe) (fuel₁ fuel₂ gas : Nat)
    (word : gas < 2^256) :
    equivalent before.cfg after.cfg .refine
      (State.execute (fuel₁+(1+pair.old.work+pair.old.spare)) before.cfg oldWorld
        (before.entry environment gas))
      (State.execute (fuel₂+(1+pair.new.work+pair.new.spare)) after.cfg newWorld
        (after.entry environment gas)) :=
  pair.old.path.revertRefines pair.new.path pair.data pair.old.halt pair.new.halt
    pair.earlier pair.cheaper pair.same fuel₁ fuel₂ gas word

end SolarTV.EVM.AbiRefinement
