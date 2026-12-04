import Certify.Audit

open Lean Certify.Audit

/-- Audit the freshly bound statement, then replay its whole closure in one native worker.
The caller gives this worker a read-only sandbox and a Lean memory cap. -/
def main (args : List String) : IO UInt32 := do
  let [name, proof, hex] := args | return 2
  let (status, fields) ← CheckFinal.check name proof (some hex)
  if status != 0 then return ← emit status fields
  let root := s!"Certified.{name}.Final"
  let theoremName := (root ++ ".final").toName
  let statement := (root ++ ".Statement").toName
  let env ← importEnv #[(name ++ ".Final").toName]
  let .ok p := Replay.plan env theoremName statement none none
    | return ← refuse "native-replay" "the published theorem has no replay plan"
  let (status, output, proofs) ← Replay.runShard p 0 1
  unless status == 0 do return ← refuse "native-replay" output
  let expected := p.names.filter fun n => p.closure[n]! matches .thmInfo _
  unless proofs == expected do
    return ← refuse "native-replay" "kernel replay omitted theorem proofs"
  emit 0 #[
    ("audit", JVal.obj fields),
    ("kernel", .str Lean.githash),
    ("closure_sha256", .str (sha256Hex p.text)),
    ("constants", .ofNat p.names.size),
    ("theorem_proofs", .ofNat proofs.size),
    ("theorem", .str theoremName.toString),
    ("statement", .str statement.toString)]
