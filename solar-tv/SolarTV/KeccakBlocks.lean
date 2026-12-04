import SolarTV.Keccak

/-! Certificates for long concrete hashes. Each rate block has a checked
input and output state. The composed witness proves the ordinary Keccak
hash of the original bytes, with padding checked in the kernel. -/

namespace SolarTV.Keccak

def rateBlocks (data : List Byte) : List (List Byte) :=
  let padded := pad data
  (List.range (padded.length / 136)).map fun i => (padded.drop (136*i)).take 136

def digestState (state : State) : EvmRules.Word :=
  (List.range 32).foldl (fun acc i => (acc <<< 8) |||
    (((state[i / 8]?.getD 0) >>> (8 * (i % 8))).setWidth 8).setWidth 256) 0

inductive BlockWalk : State → List (List Byte) → State → Prop where
  | done (state : State) : BlockWalk state [] state
  | step {state middle last block rest} : absorb state block = middle →
      BlockWalk middle rest last → BlockWalk state (block :: rest) last

theorem BlockWalk.fold {state blocks last} (walk : BlockWalk state blocks last) :
    blocks.foldl absorb state = last := by
  induction walk with
  | done => rfl
  | step absorbed _ ih => simpa only [List.foldl_cons, absorbed] using ih

theorem hash_of_walk (data : List Byte) (state : State)
    (walk : BlockWalk (List.replicate 25 0) (rateBlocks data) state) :
    hash data = digestState state := by
  have folded := walk.fold
  unfold rateBlocks at folded
  rw [List.foldl_map] at folded
  exact congrArg digestState folded

end SolarTV.Keccak
