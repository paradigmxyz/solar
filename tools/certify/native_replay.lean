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

/-- The one condition declared by the Bank certificate, between its non-vacuity
witness and its certified claim. The quantified theorem is replayed with this
condition in its statement. -/
private def bankMappingCondition (statement : Expr) : Bool := Id.run do
  let statement := statement.consumeMData
  unless statement.isAppOfArity ``And 2 do return false
  let claim := (statement.getArg! 1).consumeMData
  unless claim.isAppOfArity ``And 2 do return false
  let .forallE _ premise body _ := (claim.getArg! 1).consumeMData | return false
  let premise := premise.consumeMData
  return premise.isAppOfArity `SolidCore.Spec.MapSlotsSeparated 1 &&
    CheckFinal.natList? (premise.getArg! 0) == some [0] &&
    body.getUsedConstants.contains `SolidCore.Refinement.Shapes.Certified

/-- Continue the pinned audit after its unconditional premise check refuses
exactly Bank's declared mapping condition. All other findings and the remaining
module-axiom and fresh-byte gates still apply. -/
private def checkBank (hex : String) : IO (UInt32 × Array (String × JVal)) := do
  let (status, fields) ← CheckFinal.check "bank_native" "bank_native.Shape" (some hex)
  if status == 0 then
    return (1, #[("ok", .bool false), ("error", .str "Bank: conditional statement required")])
  let .ok verdict := (Json.parse (JVal.obj fields).compact >>= fromJson? (α := Premises.Verdict))
    | return (status, fields)
  let #[finding] := (verdict.premises.getD #[]).filter (·.refused)
    | return (status, fields)
  unless status == 1 && (verdict.error.getD "").startsWith "premises: " &&
      finding.premise == "SolidCore.Spec.MapSlotsSeparated" &&
      finding.kind == "witness" && finding.position == "hypothesis" do
    return (status, fields)
  let stmtMod := `bank_native.Statement
  let ns := `Certified.bank_native.Final
  let senv ← importEnv #[stmtMod]
  let some sval := (senv.find? (ns ++ `Statement)).bind ConstantInfo.value?
    | return (status, fields)
  unless bankMappingCondition sval do return (status, fields)
  let env ← importEnv #[`bank_native.Final]
  let (mods, decls, offenders) := guardModules env (·.getRoot == `bank_native) false
  let guard := JVal.obj #[("root", .str "bank_native"), ("modules", .ofNat mods),
    ("declarations", .ofNat decls), ("offenders", .arr (offenders.map (·.toJson)))]
  let checked := (fields.filter fun (key, _) => key != "error" && key != "ok") ++
    #[("module_axioms", guard),
      ("conditional_premises", JVal.strs ["SolidCore.Spec.MapSlotsSeparated [0]"])]
  unless offenders.isEmpty do
    return (1, checked ++ #[("ok", .bool false), ("error", .str "module axioms: Bank")])
  if let some why := CheckFinal.freshByteGate senv ns stmtMod sval hex then
    return (1, checked ++ #[("ok", .bool false), ("error", .str s!"fresh-byte gate: {why}")])
  let rows ← moduleRows env
  return (0, checked ++ #[
    ("ok", .bool true),
    ("fresh", .str s!"FRESH {ns ++ `runtimeBytes} = the {hex.length / 2} bytes this run emitted"),
    ("modules", .arr (rows.map (·.toJson)))])

/-- Audit the freshly bound statement and replay its closure in one native worker. The witness
route replays a separate, exactly named theorem that is outside the final's closure. -/
def main (args : List String) : IO UInt32 := do
  match args with
  | ["witness", mod, theoremName, statement] =>
    replayNative mod.toName theoremName.toName statement.toName #[]
  | ["bank-mapping", hex] =>
    let (status, fields) ← checkBank hex
    if status != 0 then return ← emit status fields
    replayNative `bank_native.Final `Certified.bank_native.Final.final
      `Certified.bank_native.Final.Statement #[("audit", JVal.obj fields)]
  | [name, proof, hex] =>
    let (status, fields) ← CheckFinal.check name proof (some hex)
    if status != 0 then return ← emit status fields
    let root := s!"Certified.{name}.Final"
    replayNative (name ++ ".Final").toName (root ++ ".final").toName
      (root ++ ".Statement").toName #[("audit", JVal.obj fields)]
  | _ => return 2
