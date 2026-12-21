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

/-- Replay an ERC20Mock theorem only for the freshly emitted runtime. -/
private def replayERC20Mock (hex : String) (symbolic : Bool) (source : Bool := false) :
    IO UInt32 := do
  let lib := if symbolic then `ERC20Symbolic else `erc20_mock_paths
  let stmtMod := lib ++ (if source then `SourceStatement else `Statement)
  let finalMod := lib ++ (if source then `SourceFinal else `Final)
  let ns := `Certified ++ lib
  let proofNs := if source then ns ++ `SourceProof else ns
  let stmt := proofNs ++ `Statement
  let theoremName := proofNs ++ `final
  let env ← importEnv #[stmtMod]
  let runtimeBytes := ns ++ `runtimeBytes
  let bytes := if symbolic then `SolarTV.Export.ERC20Symbolic.ERC20Mock.bytecode else runtimeBytes
  let bytesMod := if symbolic then lib ++ `Bytecode else stmtMod
  let some bytesDef := (env.find? bytes).bind ConstantInfo.value?
    | return ← refuse "native-replay" "missing ERC20Mock runtime byte list"
  let some expected := CheckFinal.hexBytes? hex
    | return ← refuse "native-replay" "fresh-byte gate: invalid runtime hex"
  unless !expected.isEmpty && CheckFinal.natList? bytesDef == some expected do
    return ← refuse "native-replay" "fresh-byte gate: ERC20Mock runtime differs"
  unless env.getModuleIdxFor? stmt == env.getModuleIdx? stmtMod &&
      env.getModuleIdxFor? bytes == env.getModuleIdx? bytesMod &&
      (env.getModuleIdx? finalMod).isNone do
    return ← refuse "native-replay" "the ERC20Mock statement must be independent of its proof"
  let some statement := (env.find? stmt).bind ConstantInfo.value?
    | return ← refuse "native-replay" "missing ERC20Mock statement definition"
  let used := statement.getUsedConstants
  if symbolic then
    unless (env.find? runtimeBytes).bind ConstantInfo.value? == some (mkConst bytes) &&
        used.contains runtimeBytes && used.contains (ns ++ `ApprovalFeedsTransfer) do
      return ← refuse "native-replay" "the ERC20Mock statement does not bind the runtime and storage link"
    if source then
      let some runs := (env.find? (proofNs ++ `runs)).bind ConstantInfo.value?
        | return ← refuse "native-replay" "missing Solidity execution predicate"
      let executions := runs.getUsedConstants
      unless used.contains (proofNs ++ `Transfer) && used.contains (proofNs ++ `Approve) &&
          used.contains (proofNs ++ `TransferFrom) && used.contains (proofNs ++ `Mint) &&
          used.contains (proofNs ++ `Burn) &&
          used.contains (proofNs ++ `ApproveThenTransferFrom) &&
          executions.contains (proofNs ++ `sourceResult) && executions.contains (ns ++ `agrees) do
        return ← refuse "native-replay" "the ERC20Mock statement does not bind the Solidity paths"
    else
      unless used.contains (ns ++ `Single) && used.contains (ns ++ `Delegated) &&
          used.contains (ns ++ `TokenEffects) do
        return ← refuse "native-replay" "the ERC20Mock statement does not bind the symbolic paths"
  else
    unless used.contains runtimeBytes && used.contains `SolarTV.ERC20MockPaths.agrees &&
        used.contains `SolarTV.ERC20MockPaths.target do
      return ← refuse "native-replay" "the statement does not bind the ERC20Mock executions"
  -- The same axiom and module-axiom gates the generic final check runs, which this
  -- path must not skip just because its statement and final modules have other names.
  let fenv ← importEnv #[finalMod]
  let (axs, _) ← (Lean.collectAxioms theoremName : CoreM (Array Name)).toIO
    { fileName := "native-replay", fileMap := default } { env := fenv }
  let axList := JVal.strs (axs.toList.map toString)
  let bad := axs.toList.filter (fun a => !allowedAxioms.contains a)
  unless bad.isEmpty do
    return ← refuse "native-replay"
      s!"{theoremName} depends on axioms beyond propext, Classical.choice and Quot.sound: {bad}"
  let (mods, decls, offenders) := guardModules fenv (·.getRoot == lib.getRoot) false
  unless offenders.isEmpty do
    return ← refuse "native-replay"
      s!"module axioms: {offenders.size} declaration(s) of {lib} are not kernel-checked"
  let guard := JVal.obj #[("root", .str lib.toString), ("modules", .ofNat mods),
    ("declarations", .ofNat decls), ("offenders", .arr (offenders.map (·.toJson)))]
  replayNative finalMod theoremName stmt #[
    ("fresh", .str s!"FRESH {bytes} = the {expected.length} bytes this run emitted"),
    ("axioms", axList),
    ("module_axioms", guard)]

/-- Replay a Solady WETH theorem only for the freshly emitted runtime. -/
private def replayWETH (hex : String) (source : Bool) : IO UInt32 := do
  let lib := `WETHSymbolic
  let stmtMod := lib ++ (if source then `SourceStatement else `Statement)
  let finalMod := lib ++ (if source then `SourceFinal else `Final)
  let ns := `Certified ++ lib
  let proofNs := if source then ns ++ `SourceProof else ns
  let stmt := proofNs ++ `Statement
  let theoremName := proofNs ++ `final
  let env ← importEnv #[stmtMod]
  let runtimeBytes := ns ++ `runtimeBytes
  let bytes := `SolarTV.Export.WETHSymbolic.WETH.bytecode
  let bytesMod := lib ++ `Bytecode
  let some bytesDef := (env.find? bytes).bind ConstantInfo.value?
    | return ← refuse "native-replay" "missing WETH runtime byte list"
  let some expected := CheckFinal.hexBytes? hex
    | return ← refuse "native-replay" "fresh-byte gate: invalid runtime hex"
  unless !expected.isEmpty && CheckFinal.natList? bytesDef == some expected do
    return ← refuse "native-replay" "fresh-byte gate: WETH runtime differs"
  unless env.getModuleIdxFor? stmt == env.getModuleIdx? stmtMod &&
      env.getModuleIdxFor? bytes == env.getModuleIdx? bytesMod &&
      (env.getModuleIdx? finalMod).isNone do
    return ← refuse "native-replay" "the WETH statement must be independent of its proof"
  let some statement := (env.find? stmt).bind ConstantInfo.value?
    | return ← refuse "native-replay" "missing WETH statement definition"
  let used := statement.getUsedConstants
  unless (env.find? runtimeBytes).bind ConstantInfo.value? == some (mkConst bytes) &&
      used.contains runtimeBytes do
    return ← refuse "native-replay" "the WETH statement does not bind the runtime"
  if source then
    let some runs := (env.find? (proofNs ++ `runs)).bind ConstantInfo.value?
      | return ← refuse "native-replay" "missing WETH deposit execution predicate"
    let some runsRecv := (env.find? (proofNs ++ `runsReceive)).bind ConstantInfo.value?
      | return ← refuse "native-replay" "missing WETH receive execution predicate"
    let dep := runs.getUsedConstants
    let recv := runsRecv.getUsedConstants
    unless used.contains (proofNs ++ `Deposit) && used.contains (proofNs ++ `Receive) &&
        used.contains (proofNs ++ `Transfer) &&
        dep.contains (proofNs ++ `sourceResultValue) && dep.contains (ns ++ `agrees) &&
        recv.contains (proofNs ++ `sourceReceiveValue) && recv.contains (ns ++ `agrees) do
      return ← refuse "native-replay" "the WETH statement does not bind the Solidity paths"
  else
    unless used.contains (ns ++ `Single) && used.contains (ns ++ `TokenEffects) do
      return ← refuse "native-replay" "the WETH statement does not bind the symbolic paths"
  let fenv ← importEnv #[finalMod]
  let (axs, _) ← (Lean.collectAxioms theoremName : CoreM (Array Name)).toIO
    { fileName := "native-replay", fileMap := default } { env := fenv }
  let axList := JVal.strs (axs.toList.map toString)
  let bad := axs.toList.filter (fun a => !allowedAxioms.contains a)
  unless bad.isEmpty do
    return ← refuse "native-replay"
      s!"{theoremName} depends on axioms beyond propext, Classical.choice and Quot.sound: {bad}"
  let (mods, decls, offenders) := guardModules fenv (·.getRoot == lib.getRoot) false
  unless offenders.isEmpty do
    return ← refuse "native-replay"
      s!"module axioms: {offenders.size} declaration(s) of {lib} are not kernel-checked"
  let guard := JVal.obj #[("root", .str lib.toString), ("modules", .ofNat mods),
    ("declarations", .ofNat decls), ("offenders", .arr (offenders.map (·.toJson)))]
  replayNative finalMod theoremName stmt #[
    ("fresh", .str s!"FRESH {bytes} = the {expected.length} bytes this run emitted"),
    ("axioms", axList),
    ("module_axioms", guard)]

/-- Audit the freshly bound statement and replay its closure in one native worker. The witness
route replays a separate, exactly named theorem that is outside the final's closure. -/
def main (args : List String) : IO UInt32 := do
  match args with
  | ["witness", mod, theoremName, statement] =>
    replayNative mod.toName theoremName.toName statement.toName #[]
  | ["erc20-mock-paths", hex] => replayERC20Mock hex false
  | ["erc20-mock-symbolic-backend", hex] => replayERC20Mock hex true
  | ["erc20-mock-symbolic-source", hex] => replayERC20Mock hex true true
  | ["solady-weth-symbolic-backend", hex] => replayWETH hex false
  | ["solady-weth-symbolic-source", hex] => replayWETH hex true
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
