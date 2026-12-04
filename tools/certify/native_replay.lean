import Certify.Audit

open Lean Certify.Audit

/-- Replay every theorem in the closure, with no shards left to trust. -/
def replayNative (mod theoremName statement : Name) (fields : Array (String × JVal)) :
    IO UInt32 := do
  let env ← importEnv #[mod]
  let .ok p := Replay.plan env theoremName statement none none
    | return ← refuse "native-replay" "the published theorem has no replay plan"
  let (status, output, proofs) ← Replay.runShard p 0 1
  unless status == 0 do return ← refuse "native-replay" output
  let expected := p.names.filter fun n => p.closure[n]! matches .thmInfo _
  unless proofs == expected do
    return ← refuse "native-replay" "kernel replay omitted theorem proofs"
  emit 0 (fields ++ #[
    ("kernel", .str Lean.githash),
    ("closure_sha256", .str (sha256Hex p.text)),
    ("constants", .ofNat p.names.size),
    ("theorem_proofs", .ofNat proofs.size),
    ("theorem", .str theoremName.toString),
    ("statement", .str statement.toString)])

/-- Audit the freshly bound statement and replay its closure in one native worker. The witness
route replays a separate, exactly named theorem that is outside the final's closure. -/
def main (args : List String) : IO UInt32 := do
  match args with
  | ["witness", mod, theoremName, statement] =>
    replayNative mod.toName theoremName.toName statement.toName #[]
  | [name, proof, hex] =>
    let (status, fields) ← CheckFinal.check name proof (some hex)
    if status != 0 then return ← emit status fields
    let root := s!"Certified.{name}.Final"
    replayNative (name ++ ".Final").toName (root ++ ".final").toName
      (root ++ ".Statement").toName #[("audit", JVal.obj fields)]
  | _ => return 2
