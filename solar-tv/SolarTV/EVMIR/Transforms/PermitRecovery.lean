import SolarTV.EVMIR.Transforms.FlashEntry
import SolarTV.EVMIR.Transforms.ERC20Layout

/-! A short recovery precompile burns its forwarded EIP-150 budget.
In the emitted permit failure route, the retained balance cannot pay
the parent continuation. -/

namespace SolarTV.EVM.PermitRecovery
open EvmRules SolarTV.Execution State

structure Site (cfg : Config) (world : Journal) (frame : Frame) where
  inputStart : Word
  inputSize : Word
  outStart : Word
  outSize : Word
  tail : Stack
  fork : cfg.fork = .cancun
  known : cfg.unknownCode = none
  gasSchema : available cfg 0x5a = ⟨true,2,0,0,1⟩
  callSchema : available cfg 0xfa = ⟨true,2600,0,6,1⟩
  gasOp : frame.code[frame.pc]? = some 0x5a
  callOp : frame.code[frame.pc+1]? = some 0xfa
  shape : frame.stack = 1 :: inputStart :: inputSize :: outStart :: outSize :: tail
  room : tail.length+5 < 1024
  depth : frame.environment.depth < 1024
  empty : (account world 1).code = []
  input : expand frame.memory inputStart.toNat inputSize.toNat = .ok frame.memory
  output : expand frame.memory outStart.toNat outSize.toNat = .ok frame.memory

def Site.fee {cfg : Config} {world : Journal} {frame : Frame} (_ : Site cfg world frame) : Nat :=
  callBoundaryCharge cfg world ⟨.staticcall,1,0,[]⟩ 0xfa 0 0 0

def Site.failed {cfg : Config} {world : Journal} {frame : Frame} (site : Site cfg world frame) :
    Frame :=
  {frame with pc := frame.pc+2, stack := 0 :: site.tail, returnData := []}

def Site.returned {cfg : Config} {world : Journal} {frame : Frame} (site : Site cfg world frame) :
    Frame :=
  let data := Precompiles.Signatures.recover (readBytes frame.memory site.inputStart.toNat site.inputSize.toNat)
  {frame with
    pc := frame.pc+2
    stack := 1 :: site.tail
    returnData := data
    memory := writeBytes frame.memory site.outStart.toNat (data.take site.outSize.toNat)}

theorem funded (site : Site cfg world frame) :
    FundedTrace cfg world frame (warmAddress world 1) site.returned 2
      (2+site.fee+3047) (2+site.fee+3000) :=
  funded_recovery cfg world frame site.inputStart site.inputSize site.outStart site.outSize
    site.tail site.fork site.known site.gasSchema site.callSchema site.gasOp site.callOp
    site.shape site.room site.depth site.empty site.input site.output

private theorem be_word {n : Nat} (word : n < 2^256) :
    Precompiles.be 32 n = wordBytes (BitVec.ofNat 256 n) := by
  apply List.map_congr_left
  intro _ _
  apply BitVec.eq_of_toNat_eq
  simp [BitVec.toNat_ushiftRight, Nat.mod_eq_of_lt word]

private theorem decoded_word (word : Word) : readWord (wordBytes word) 0 = word := by
  unfold readWord
  rw [show readBytes (wordBytes word) 0 32 = wordBytes word from
    wordBytes_length word ▸ readBytes_entire (wordBytes word)]
  rw [← BitVec.flattenList_eq_flattenListFast]
  exact flatten_wordBytes word

/-- Recovery has exactly the two return forms consumed by the permit
comparison. The nonempty form contains the full zero-padded address word. -/
theorem recovery_shape (input : List Byte) :
    Precompiles.Signatures.recover input = [] ∨
      Precompiles.Signatures.recover input =
        wordBytes (readWord (Precompiles.Signatures.recover input) 0) := by
  unfold Precompiles.Signatures.recover
  dsimp only [Id.run]
  split
  · exact Or.inl rfl
  split
  · split
    · rename_i x y _
      right
      have small : ((Keccak.hash (Precompiles.be 32 x ++ Precompiles.be 32 y)).setWidth 160).toNat <
          2^256 := Nat.lt_trans (BitVec.isLt _) (by decide)
      rw [be_word small]
      change wordBytes _ = wordBytes (readWord (wordBytes _) 0)
      rw [decoded_word]
    · exact Or.inl rfl
  · exact Or.inl rfl

private theorem short_advance (cfg : Config) (execute : ChildExecutor) (world : Journal)
    (parent : Frame) (input : List Byte) (offset count requested : Nat)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none)
    (depth : parent.environment.depth < 1024) (covers : parent.gas ≤ requested)
    (short : parent.gas < 3047) :
    advance cfg execute (.call ⟨.staticcall,1,0,input⟩ offset count requested
      ⟨1,[],false⟩ world parent) =
      .ok (.inr (0,warmAddress world 1,{parent with
        stack := 0 :: parent.stack, returnData := [], gas := parent.gas/64})) := by
  let supplied := parent.gas-parent.gas/64
  have enough : supplied ≤ requested := Nat.le_trans (Nat.sub_le ..) covers
  have forwarded : Calls.forwardGas cfg.fork parent.gas requested false = some ⟨supplied,supplied⟩ := by
    simp [Calls.forwardGas, fork, Fork.atLeast, Fork.ordinal, supplied, Nat.min_eq_right enough]
  have unpaid : supplied < 3000 := by dsimp [supplied]; omega
  have balance : parent.gas-supplied = parent.gas/64 := by
    dsimp [supplied]
    have := Nat.div_le_self parent.gas 64
    omega
  have noWrite : writeBytes parent.memory offset [] = parent.memory :=
    writeBytes_existing _ _ _ (readBytes_zero _ _)
  rw [fork] at forwarded
  simp [advance, Nat.not_le_of_gt depth, forwarded, Calls.hasValue, executeCall,
    Precompiles.execute, Precompiles.price, known, fork, precompile, Fork.atLeast,
    Fork.ordinal, unpaid, noWrite, balance, Bind.bind, Except.bind, Pure.pure, Except.pure]

/-- A short recovery leaves at most 47 gas for the physical continuation.
The continuation proof may cover several control-flow paths. -/
theorem unpaidAfter (site : Site cfg world frame) {steps : Nat}
    (failure : ∀ fuel balance, balance ≤ 47 →
      FlashEntry.OutOfGas (run (fuel+steps) cfg (warmAddress world 1) {site.failed with gas := balance}))
    (fuel gas : Nat) (word : gas < 2^256)
    (short : gas < 2+site.fee+3047) :
    FlashEntry.OutOfGas (run (fuel+steps+2) cfg world {frame with gas}) := by
  let caller := MessageBoundary.afterGas {frame with gas}
  let request := BitVec.ofNat 256 (gas-2)
  let parent := {frame with pc := frame.pc+2, stack := site.tail, gas := gas-2-site.fee}
  let payload := readBytes frame.memory site.inputStart.toNat site.inputSize.toNat
  have room : frame.stack.length < 1024 := by simpa [site.shape, Nat.add_assoc] using site.room
  have gasAction := MessageBoundary.sample cfg world {frame with gas} site.gasOp site.gasSchema room
  change instruction cfg world {frame with gas} =
    (if gas < 2 then stepExhausted world else .ok (.next world caller)) at gasAction
  by_cases gasShort : gas < 2
  · rw [show fuel+steps+2 = (fuel+steps+1)+1 by omega,
      run_done (fuel+steps+1) (by simpa only [gasShort, ite_true, stepExhausted] using gasAction)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  rw [show fuel+steps+2 = (fuel+steps+1)+1 by omega,
    run_next _ (by simpa only [gasShort, ite_false] using gasAction)]
  have staticCall := MessageBoundary.staticCall cfg world caller 2600 request 1
    site.inputStart site.inputSize site.outStart site.outSize site.tail
    (by simp [caller, MessageBoundary.afterGas, request, site.shape]) site.callOp site.callSchema
    (by rw [site.fork]; decide) (by have := site.room; omega)
  have bare : (account world 1#160).code = [] := site.empty
  have tariff : callBoundaryCharge cfg world ⟨.staticcall,1#160,0#256,[]⟩ 0xfa 0 0 0 =
      site.fee := rfl
  have inCharge := MIR.CallDebit.memoryCharge_zero _ _ _ site.input
  have outCharge := MIR.CallDebit.memoryCharge_zero _ _ _ site.output
  have issued : instruction cfg world caller =
      if gas-2 < site.fee then stepExhausted world else
        .ok (.call ⟨.staticcall,1,0,payload⟩ site.outStart.toNat site.outSize.toNat request.toNat
          ⟨1,[],false⟩ (warmAddress world 1) parent) := by
    rw [staticCall]
    by_cases short : gas-2 < site.fee <;>
      simp [MessageBoundary.staticAction, caller, MessageBoundary.afterGas, executionCode,
        delegationTarget, site.fork, Fork.atLeast, Fork.ordinal, site.known, bare, tariff,
        withMemory, inCharge, outCharge, site.input, site.output, short, parent, payload,
        Bind.bind, Except.bind, Nat.add_assoc]
  by_cases accessShort : gas-2 < site.fee
  · rw [run_done _ (by simpa only [accessShort, ite_true, stepExhausted] using issued)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  have wordEq : request.toNat = gas-2 := by
    simp [request, Nat.mod_eq_of_lt (by omega : gas-2 < 2^256)]
  have advanced := short_advance cfg (run (fuel+steps) cfg) (warmAddress world 1)
    parent payload site.outStart.toNat site.outSize.toNat request.toNat
    site.fork site.known site.depth (by rw [wordEq]; exact Nat.sub_le ..) (by dsimp [parent]; omega)
  have result : advance cfg (run (fuel+steps) cfg)
      (.call ⟨.staticcall,1,0,payload⟩ site.outStart.toNat site.outSize.toNat request.toNat
        ⟨1,[],false⟩ (warmAddress world 1) parent) =
      .ok (.inr (0,warmAddress world 1,{site.failed with gas := (gas-2-site.fee)/64})) := by
    simpa only [parent, Site.failed, MIR.CallDebit.warmTwice] using advanced
  rw [GasTrace.run_signal (fuel+steps) (by simpa only [accessShort, ite_false] using issued), result]
  simp only [Bind.bind, Except.bind, Nat.sub_zero]
  have retained : (gas-2-site.fee)/64 ≤ 47 := by omega
  obtain ⟨halt,ran,stop,data,remaining⟩ := failure fuel _ retained
  rw [ran]
  exact ⟨_,rfl,stop,data,remaining⟩

/-- Use a single metered prefix when all short recoveries take that path. -/
theorem unpaid (site : Site cfg world frame)
    (failure : MeteredPrefix cfg (warmAddress world 1) site.failed finalWorld finalFrame steps debit)
    (price : 47 < debit) (fuel gas : Nat) (word : gas < 2^256)
    (short : gas < 2+site.fee+3047) :
    FlashEntry.OutOfGas (run (fuel+steps+2) cfg world {frame with gas}) := by
  apply unpaidAfter site _ fuel gas word short
  intro more balance retained
  exact (FlashEntry.Segment.metered failure).unpaid (by omega) more

/-- Join the short recovery branch and the funded continuation. The threshold
includes both the precompile admission budget and the parent's net debit. -/
theorem finish (site : Site cfg world frame)
    (failure : MeteredPrefix cfg (warmAddress world 1) site.failed failedWorld failedFrame failSteps failDebit)
    (price : 47 < failDebit)
    (tail : FlashEntry.Segment cfg (warmAddress world 1) site.returned finalWorld finalFrame
      (gas-(2+site.fee+3000)) steps debit)
    (result : Result)
    (halt : ∀ balance, instruction cfg finalWorld {finalFrame with gas := balance} =
      .ok (.done {result with gas := balance}))
    (room : failSteps ≤ 1+steps) (fuel : Nat) (word : gas < 2^256) :
    let execution := run (fuel+1+steps+2) cfg world {frame with gas}
    let minimum := 2+site.fee+3047
    let total := 2+site.fee+3000+debit
    if gas < max minimum total then FlashEntry.OutOfGas execution
    else execution = .ok {result with gas := gas-total, work := result.work+1+steps+2} := by
  dsimp only
  by_cases short : gas < 2+site.fee+3047
  · have whole : gas < max (2+site.fee+3047) (2+site.fee+3000+debit) :=
      Nat.lt_of_lt_of_le short (Nat.le_max_left ..)
    rw [ite_eq_left whole,
      show fuel+1+steps+2 = (fuel+(1+steps-failSteps))+failSteps+2 by omega]
    exact unpaid site failure price _ gas word short
  rw [(funded site).run (fuel+1+steps) gas (by omega) word]
  by_cases afterShort : gas-(2+site.fee+3000) < debit
  · have whole : gas < max (2+site.fee+3047) (2+site.fee+3000+debit) := by omega
    simp only [whole, ite_true]
    obtain ⟨outcome,ran,stopped,data,remaining⟩ := tail.unpaid afterShort (fuel+1)
    rw [ran]
    exact ⟨_,rfl,stopped,data,remaining⟩
  · have whole : ¬gas < max (2+site.fee+3047) (2+site.fee+3000+debit) := by omega
    simp only [whole, ite_false]
    rw [tail.paid (by omega) (fuel+1), run_done fuel (halt _)]
    simp [Except.map, Nat.sub_sub]

theorem invalid_revert (cfg : Config) (world : Journal) (frame : Frame) (tail : Stack)
    (opcode : frame.code[frame.pc]? = some 0xfd)
    (schema : available cfg 0xfd = ⟨true,0,0,2,0⟩)
    (shape : frame.stack = 28 :: 4 :: tail) (room : tail.length ≤ 1024)
    (memory : expand frame.memory 28 4 = .ok frame.memory)
    (data : readBytes frame.memory 28 4 = [0xdd,0xaf,0xba,0xef]) (gas : Nat) :
    instruction cfg world {frame with gas} =
      .ok (.done ⟨.reverted,[0xdd,0xaf,0xba,0xef],world,gas,0⟩) := by
  have inside := (List.getElem?_eq_some_iff.mp opcode).1
  have cost := MIR.CallDebit.memoryCharge_zero _ _ _ memory
  simp [instruction, instructionWithImage, Nat.not_le_of_gt inside, opcode, schema, shape,
    pureOp, withMemory, cost, memory, data, Bind.bind, Except.bind] <;> omega

/-- Start the checked recovery routes at ABI entry, with the pricing
probe's gas kept separate from the actual transaction budget. -/
theorem at_entry {cfg : Config} {startWorld callWorld failedWorld finalWorld : Journal}
    {start call failedFrame finalFrame : Frame} {preSteps preDebit failSteps failDebit steps debit : Nat}
    (entry : MeteredPrefix cfg startWorld start callWorld call preSteps preDebit)
    (site : Site cfg callWorld call)
    (failure : MeteredPrefix cfg (warmAddress callWorld 1) site.failed failedWorld failedFrame failSteps failDebit)
    (price : 47 < failDebit) (fuel gas : Nat) (word : gas < 2^256)
    (tail : FlashEntry.Segment cfg (warmAddress callWorld 1) site.returned finalWorld finalFrame
      ((gas-preDebit)-(2+site.fee+3000)) steps debit)
    (result : Result)
    (halt : ∀ balance, instruction cfg finalWorld {finalFrame with gas := balance} =
      .ok (.done {result with gas := balance}))
    (room : failSteps ≤ 1+steps) :
    let execution := run (fuel+1+steps+2+preSteps) cfg startWorld {start with gas}
    let minimum := 2+site.fee+3047
    let total := 2+site.fee+3000+debit
    if gas < preDebit+max minimum total then FlashEntry.OutOfGas execution
    else execution = .ok {result with gas := gas-(preDebit+total), work := result.work+1+steps+2+preSteps} := by
  dsimp only
  by_cases before : gas < preDebit
  · have short : gas < preDebit+max (2+site.fee+3047) (2+site.fee+3000+debit) := by omega
    rw [ite_eq_left short]
    obtain ⟨outcome,ran,stop,data,remaining,_⟩ := entry.unpaid (fuel+1+steps+2) gas before
    exact ⟨outcome,ran,stop,data,remaining⟩
  rw [entry.paid (fuel+1+steps+2) gas (by omega)]
  have finished := finish site failure price tail result halt room fuel (by omega)
  by_cases short : gas-preDebit < max (2+site.fee+3047) (2+site.fee+3000+debit)
  · have total : gas < preDebit+max (2+site.fee+3047) (2+site.fee+3000+debit) := by omega
    simp only [short, total, ite_true] at finished ⊢
    obtain ⟨outcome,ran,stop,data,remaining⟩ := finished
    rw [ran]
    exact ⟨_,rfl,stop,data,remaining⟩
  · have total : ¬gas < preDebit+max (2+site.fee+3047) (2+site.fee+3000+debit) := by omega
    simp only [short, total, ite_false] at finished ⊢
    rw [finished]
    simp [Bind.bind, Except.bind, Pure.pure, Except.pure, Nat.sub_sub]

def calldata (owner spender : Address) (value deadline : Word) (v : BitVec 8) (r s : Word) :
    List Byte :=
  [0xd5,0x05,0xac,0xcf] ++ wordBytes (owner.setWidth 256) ++ wordBytes (spender.setWidth 256) ++
    wordBytes value ++ wordBytes deadline ++ wordBytes (v.setWidth 256) ++ wordBytes r ++ wordBytes s

/-- A checked store in the funded continuation. The Cancun SSTORE sentry
can require more gas than the operation actually consumes. -/
structure Store (cfg : Config) (journal : Journal) (frame : Frame) (code : CodeChunks) where
  slot : Word
  value : Word
  tail : Stack
  image : frame.code = code.bytes
  opcode : code.get? frame.pc = some 0x55
  fork : cfg.fork = .cancun
  schema : available cfg 0x55 = ⟨true,5000,0,2,0⟩
  writable : frame.environment.isStatic = false
  inside : frame.pc < code.size
  shape : frame.stack = slot :: value :: tail
  height : tail.length ≤ 1024

namespace Store

variable {cfg : Config} {journal : Journal} {frame : Frame} {code : CodeChunks}

def journalAfter (store : Store cfg journal frame code) : Journal :=
  ERC20Layout.storeSlot cfg journal frame.environment.address store.slot store.value

def frameAfter (store : Store cfg journal frame code) : Frame :=
  {frame with pc := frame.pc+1, stack := store.tail, gas := 0}

def debit (store : Store cfg journal frame code) (gas : Nat) : Nat :=
  let quote := (ERC20Layout.storePrice cfg journal frame.environment.address store.slot store.value).gas
  let minimum := max 2301 quote
  if gas < minimum then minimum else quote

theorem segment (store : Store cfg journal frame code) (gas : Nat) :
    FlashEntry.Segment cfg journal frame store.journalAfter store.frameAfter gas 1 (store.debit gas) := by
  let quote := (ERC20Layout.storePrice cfg journal frame.environment.address store.slot store.value).gas
  have instruction := ERC20Layout.storeInstruction cfg journal code frame.environment frame.pc
    store.slot store.value store.tail frame.memory frame.returnData gas store.fork store.schema store.writable
    store.inside store.height
  have inputFrame :
      ({ERC20Layout.frame code frame.environment frame.pc
        (store.slot :: store.value :: store.tail) frame.memory with returnData := frame.returnData, gas} : Frame) =
      {frame with gas} := by
    simp [ERC20Layout.frame, store.image, store.shape]
  have outputFrame :
      ({ERC20Layout.frame code frame.environment (frame.pc+1) store.tail frame.memory
        with returnData := frame.returnData, gas := gas-quote} : Frame) =
      {store.frameAfter with gas := gas-quote} := by
    simp [ERC20Layout.frame, frameAfter, store.image]
  dsimp only at instruction
  rw [inputFrame, outputFrame] at instruction
  have action := ERC20Layout.opcodeAt cfg journal code frame gas 0x55 _ store.image store.opcode instruction
  change State.instruction cfg journal {frame with gas} =
    (if gas < max 2301 quote then stepExhausted journal else
      .ok (.next store.journalAfter {store.frameAfter with gas := gas-quote})) at action
  by_cases short : gas < max 2301 quote
  · have cost : store.debit gas = max 2301 quote := ite_eq_left short
    constructor
    · omega
    · intro _ fuel
      exact ⟨_,run_done fuel (by simpa only [short, ite_true, stepExhausted] using action),rfl,rfl,rfl⟩
  · have cost : store.debit gas = quote := ite_eq_right short
    have enough : quote ≤ gas := by omega
    constructor
    · intro _ fuel
      rw [cost,run_next fuel (by simpa only [short, ite_false] using action)]
      cases run fuel cfg store.journalAfter {store.frameAfter with gas := gas-quote} <;> rfl
    · omega

end Store

end SolarTV.EVM.PermitRecovery
